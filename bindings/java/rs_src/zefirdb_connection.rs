use crate::errors::{
    Result, ZefirDBError, ZEFIRDB_ETC, ZEFIRDB_FAILED_TO_PARSE_BYTE_ARRAY,
    ZEFIRDB_FAILED_TO_PREPARE_STATEMENT,
};
use crate::utils::{set_err_msg_and_throw_exception, utf8_byte_arr_to_str};
use crate::zefirdb_statement::ZefirStatement;
use jni::objects::{JByteArray, JObject};
use jni::sys::jlong;
use jni::JNIEnv;
use std::sync::Arc;
use zefirdb_core::Connection;

#[derive(Clone)]
pub(crate) struct ZefirConnection {
    pub(crate) conn: Arc<Connection>,
    pub(crate) _io: Arc<dyn zefirdb_core::IO>,
}

impl ZefirConnection {
    pub(crate) fn new(conn: Arc<Connection>, io: Arc<dyn zefirdb_core::IO>) -> Self {
        ZefirConnection { conn, _io: io }
    }

    #[allow(clippy::wrong_self_convention)]
    pub(crate) fn to_ptr(self) -> jlong {
        Box::into_raw(Box::new(self)) as jlong
    }

    fn drop(ptr: jlong) {
        let _boxed = unsafe { Box::from_raw(ptr as *mut ZefirConnection) };
    }
}

fn to_zefirdb_connection(ptr: jlong) -> Result<&'static mut ZefirConnection> {
    if ptr == 0 {
        Err(ZefirDBError::InvalidConnectionPointer)
    } else {
        unsafe { Ok(&mut *(ptr as *mut ZefirConnection)) }
    }
}

#[no_mangle]
pub extern "system" fn Java_org_zefirdb_core_ZefirConnection__1close<'local>(
    mut env: JNIEnv<'local>,
    obj: JObject<'local>,
    connection_ptr: jlong,
) {
    if connection_ptr == 0 {
        let e = ZefirDBError::InvalidConnectionPointer;
        set_err_msg_and_throw_exception(&mut env, obj, ZEFIRDB_ETC, e.to_string());
        return;
    }
    ZefirConnection::drop(connection_ptr);
}

#[no_mangle]
pub extern "system" fn Java_org_zefirdb_core_ZefirConnection_prepareUtf8<'local>(
    mut env: JNIEnv<'local>,
    obj: JObject<'local>,
    connection_ptr: jlong,
    sql_bytes: JByteArray<'local>,
) -> jlong {
    let connection = match to_zefirdb_connection(connection_ptr) {
        Ok(conn) => conn,
        Err(e) => {
            set_err_msg_and_throw_exception(&mut env, obj, ZEFIRDB_ETC, e.to_string());
            return 0;
        }
    };

    let sql = match utf8_byte_arr_to_str(&env, sql_bytes) {
        Ok(sql) => sql,
        Err(e) => {
            set_err_msg_and_throw_exception(
                &mut env,
                obj,
                ZEFIRDB_FAILED_TO_PARSE_BYTE_ARRAY,
                e.to_string(),
            );
            return 0;
        }
    };

    match connection.conn.prepare(sql) {
        Ok(stmt) => ZefirStatement::new(stmt, connection.clone()).to_ptr(),
        Err(e) => {
            set_err_msg_and_throw_exception(
                &mut env,
                obj,
                ZEFIRDB_FAILED_TO_PREPARE_STATEMENT,
                e.to_string(),
            );
            0
        }
    }
}

#[no_mangle]
pub extern "system" fn Java_org_zefirdb_core_ZefirConnection__1getAutoCommit<'local>(
    mut env: JNIEnv<'local>,
    obj: JObject<'local>,
    connection_ptr: jlong,
) -> jni::sys::jboolean {
    let connection = match to_zefirdb_connection(connection_ptr) {
        Ok(conn) => conn,
        Err(e) => {
            set_err_msg_and_throw_exception(&mut env, obj, ZEFIRDB_ETC, e.to_string());
            return 0; // equivalent to false, but exception is thrown
        }
    };

    if connection.conn.get_auto_commit() {
        1
    } else {
        0
    }
}
