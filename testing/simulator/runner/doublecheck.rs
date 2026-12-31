use std::{
    fs,
    sync::{Arc, Mutex},
};

use crate::{
    model::interactions::{ConnectionState, InteractionPlanIterator, InteractionPlanState},
    runner::execution::ExecutionContinuation,
};

use super::{
    env::SimulatorEnv,
    execution::{Execution, ExecutionHistory, ExecutionResult},
};

pub(crate) fn run_simulation(
    env: Arc<Mutex<SimulatorEnv>>,
    doublecheck_env: Arc<Mutex<SimulatorEnv>>,
    plan: impl InteractionPlanIterator,
    last_execution: Arc<Mutex<Execution>>,
) -> ExecutionResult {
    tracing::info!("Executing database interaction plan...");

    let num_conns = {
        let env = env.lock().unwrap();
        env.connections.len()
    };

    let mut conn_states = (0..num_conns)
        .map(|_| ConnectionState::default())
        .collect::<Vec<_>>();

    let mut doublecheck_states = conn_states.clone();

    let mut state = InteractionPlanState {
        interaction_pointer: 0,
    };

    let mut result = execute_plans(
        env.clone(),
        doublecheck_env.clone(),
        plan,
        &mut state,
        &mut conn_states,
        &mut doublecheck_states,
        last_execution,
    );

    {
        env.clear_poison();
        let env = env.lock().unwrap();

        doublecheck_env.clear_poison();
        let doublecheck_env = doublecheck_env.lock().unwrap();

        // Memory I/O keeps the database files in memory, but the comparison
        // reads them from disk.
        env.io
            .persist_files()
            .expect("persist the default database files");
        doublecheck_env
            .io
            .persist_files()
            .expect("persist the doublecheck database files");
        // Check if the database files are the same
        let db = fs::read(env.get_db_path()).expect("should be able to read default database file");
        let doublecheck_db = fs::read(doublecheck_env.get_db_path())
            .expect("should be able to read doublecheck database file");

        if db != doublecheck_db {
            tracing::error!("Database files are different, check binary diffs for more details.");
            tracing::debug!("Default database path: {}", env.get_db_path().display());
            tracing::debug!(
                "Doublecheck database path: {}",
                doublecheck_env.get_db_path().display()
            );
            result.error = result.error.or_else(|| {
                Some(zefirdb_core::ZefirError::InternalError(
                    "database files are different, check binary diffs for more details.".into(),
                ))
            });
        }
    }

    tracing::info!("Simulation completed");

    result
}

fn execute_plans(
    env: Arc<Mutex<SimulatorEnv>>,
    doublecheck_env: Arc<Mutex<SimulatorEnv>>,
    mut plan: impl InteractionPlanIterator,
    state: &mut InteractionPlanState,
    conn_states: &mut [ConnectionState],
    doublecheck_states: &mut [ConnectionState],
    last_execution: Arc<Mutex<Execution>>,
) -> ExecutionResult {
    let mut history = ExecutionHistory::new();

    let mut env = env.lock().unwrap();
    let mut doublecheck_env = doublecheck_env.lock().unwrap();

    env.clear_tables();
    doublecheck_env.clear_tables();

    // Use the doublecheck environment so we don't generate unsupported power-loss operations.
    let mut interaction = plan
        .next(&mut doublecheck_env)
        .expect("we should always have at least 1 interaction to start");

    let now = std::time::Instant::now();

    for _tick in 0..env.opts.ticks {
        let connection_index = interaction.connection_index;
        let zefirdb_conn_state = &mut conn_states[connection_index];
        let doublecheck_conn_state = &mut doublecheck_states[connection_index];

        history
            .history
            .push(Execution::new(connection_index, state.interaction_pointer));
        let mut last_execution = last_execution.lock().unwrap();
        last_execution.connection_index = connection_index;
        last_execution.interaction_index = state.interaction_pointer;

        // first execute zefirdb
        let zefirdb_res =
            super::execution::execute_plan(&mut env, &interaction, zefirdb_conn_state);

        // second execute doublecheck
        let doublecheck_res = super::execution::execute_plan(
            &mut doublecheck_env,
            &interaction,
            doublecheck_conn_state,
        );

        // Compare results
        let next = match compare_results(
            zefirdb_res,
            zefirdb_conn_state,
            doublecheck_res,
            doublecheck_conn_state,
        ) {
            Ok(next) => next,
            Err(err) => return ExecutionResult::new(history, Some(err)),
        };

        match next {
            ExecutionContinuation::Stay => {}
            ExecutionContinuation::NextInteractionOutsideThisProperty => {
                // Skip remaining interactions in this property by advancing until we
                // find an interaction with a different id (i.e., a different property)
                let current_property_id = interaction.id();
                loop {
                    state.interaction_pointer += 1;
                    let Some(new_interaction) = plan.next(&mut doublecheck_env) else {
                        // No more interactions, we're done
                        return ExecutionResult::new(history, None);
                    };
                    if new_interaction.id() != current_property_id {
                        interaction = new_interaction;
                        break;
                    }
                }
            }
            ExecutionContinuation::NextInteraction => {
                state.interaction_pointer += 1;
                let Some(new_interaction) = plan.next(&mut doublecheck_env) else {
                    break;
                };
                interaction = new_interaction;
            }
        }

        // Check if the maximum time for the simulation has been reached
        if now.elapsed().as_secs() >= env.opts.max_time_simulation as u64 {
            return ExecutionResult::new(
                history,
                Some(zefirdb_core::ZefirError::InternalError(
                    "maximum time for simulation reached".into(),
                )),
            );
        }
    }

    ExecutionResult::new(history, None)
}

fn compare_results(
    zefirdb_res: zefirdb_core::Result<ExecutionContinuation>,
    zefirdb_state: &mut ConnectionState,
    doublecheck_res: zefirdb_core::Result<ExecutionContinuation>,
    doublecheck_state: &mut ConnectionState,
) -> zefirdb_core::Result<ExecutionContinuation> {
    let next = match (zefirdb_res, doublecheck_res) {
        (Ok(v1), Ok(v2)) => {
            assert_eq!(v1, v2);
            let zefirdb_values = zefirdb_state.stack.last();
            let doublecheck_values = doublecheck_state.stack.last();
            match (zefirdb_values, doublecheck_values) {
                (Some(zefirdb_values), Some(doublecheck_values)) => {
                    match (zefirdb_values, doublecheck_values) {
                        (Ok(zefirdb_values), Ok(doublecheck_values)) => {
                            if zefirdb_values != doublecheck_values {
                                tracing::error!(
                                    "returned values from zefirdb and doublecheck results do not match"
                                );
                                tracing::debug!("zefirdb values {:?}", zefirdb_values);
                                tracing::debug!("doublecheck values {:?}", doublecheck_values);
                                return Err(zefirdb_core::ZefirError::InternalError(
                                            "returned values from zefirdb and doublecheck results do not match".into(),
                                        ));
                            }
                            v1
                        }
                        (Err(zefirdb_err), Err(doublecheck_err)) => {
                            if zefirdb_err.to_string() != doublecheck_err.to_string() {
                                tracing::error!("zefirdb and doublecheck errors do not match");
                                tracing::error!("zefirdb error {}", zefirdb_err);
                                tracing::error!("doublecheck error {}", doublecheck_err);
                                return Err(zefirdb_core::ZefirError::InternalError(
                                    "zefirdb and doublecheck errors do not match".into(),
                                ));
                            }
                            v1
                        }
                        (Ok(zefirdb_result), Err(doublecheck_err)) => {
                            tracing::error!(
                                "zefirdb and doublecheck results do not match, zefirdb returned values but doublecheck failed"
                            );
                            tracing::error!("zefirdb values {:?}", zefirdb_result);
                            tracing::error!("doublecheck error {}", doublecheck_err);
                            return Err(zefirdb_core::ZefirError::InternalError(
                                "zefirdb and doublecheck results do not match".into(),
                            ));
                        }
                        (Err(zefirdb_err), Ok(_)) => {
                            tracing::error!(
                                "zefirdb and doublecheck results do not match, zefirdb failed but doublecheck returned values"
                            );
                            tracing::error!("zefirdb error {}", zefirdb_err);
                            return Err(zefirdb_core::ZefirError::InternalError(
                                "zefirdb and doublecheck results do not match".into(),
                            ));
                        }
                    }
                }
                (None, None) => v1,
                _ => {
                    tracing::error!("zefirdb and doublecheck results do not match");
                    return Err(zefirdb_core::ZefirError::InternalError(
                        "zefirdb and doublecheck results do not match".into(),
                    ));
                }
            }
        }
        (Err(err), Ok(_)) => {
            tracing::error!("zefirdb and doublecheck results do not match");
            tracing::error!("zefirdb error {}", err);
            return Err(err);
        }
        (Ok(val), Err(err)) => {
            tracing::error!("zefirdb and doublecheck results do not match");
            tracing::error!("zefirdb {:?}", val);
            tracing::error!("doublecheck error {}", err);
            return Err(err);
        }
        (Err(err), Err(err_doublecheck)) => {
            if err.to_string() != err_doublecheck.to_string() {
                tracing::error!("zefirdb and doublecheck errors do not match");
                tracing::error!("zefirdb error {}", err);
                tracing::error!("doublecheck error {}", err_doublecheck);
                return Err(zefirdb_core::ZefirError::InternalError(
                    "zefirdb and doublecheck errors do not match".into(),
                ));
            }
            ExecutionContinuation::NextInteraction
        }
    };
    Ok(next)
}
