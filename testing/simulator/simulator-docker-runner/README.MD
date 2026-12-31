# ZefirDB Simulator Docker Runner

This directory contains the script that runs inside the `zefirdb-sim` Docker image. The script continuously runs the `zefirdb-sim` program in a loop until it encounters a panic, at which point it automatically creates a GitHub issue in the `zefirdb` repository.

## What it does

1. You build the zefirdb-sim image from [Dockerfile.simulator](./Dockerfile.simulator). No CI workflow publishes it
2. When the container starts, this script:
   - Runs the [zefirdb-sim](../Cargo.toml) program with a random seed
   - If a panic occurs:
     - Captures the seed value and commit hash
     - Creates a GitHub issue with reproduction steps
     - Includes panic output and relevant metadata
   - Continues running with a new seed until a panic occurs or TIME_LIMIT_MINUTES is reached

The script acts as the entrypoint for the Docker container, automatically starting the simulation loop when the container launches.

## How do I see the open issues created by the simulator?

[GitHub issues](https://github.com/ZefirDB/ZefirDB/issues?q=is%3Aissue+is%3Aopen+label%3A%22automated%22)
