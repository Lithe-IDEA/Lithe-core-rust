//! Ownership-safe C ABI wrappers for the JSON command and cancellation APIs.

use std::ffi::{CStr, CString};
use std::os::raw::c_char;

/// Returns a pointer to the static, NUL-terminated Core ABI version.
///
/// The pointer remains valid for the lifetime of the process and must not be
/// passed to [`lithe_core_free_string`].
#[no_mangle]
pub extern "C" fn lithe_core_version() -> *const c_char {
    static VERSION: &[u8] = b"0.1.0\0";
    VERSION.as_ptr().cast()
}

/// Classifies a borrowed UTF-8 document without copying it into a JSON envelope.
/// Returns 1 for plain text, 0 for binary control characters, and -1 for invalid input.
/// An empty slice is plain text; embedded NUL is inspected rather than terminating the input.
///
/// # Safety
/// `bytes` must point to `length` readable bytes for this call, or be null when length is zero.
#[no_mangle]
pub unsafe extern "C" fn lithe_core_is_plain_text(bytes: *const u8, length: usize) -> i32 {
    if length == 0 {
        return 1;
    }
    if bytes.is_null() || length > isize::MAX as usize {
        return -1;
    }
    match std::str::from_utf8(std::slice::from_raw_parts(bytes, length)) {
        Ok(text) => i32::from(crate::project::is_plain_text(text)),
        Err(_) => -1,
    }
}

/// Executes one JSON request through the stable C ABI.
///
/// The returned string is owned by the caller and must be released exactly
/// once with [`lithe_core_free_string`].
///
/// # Safety
///
/// `request` must be null or point to a readable, NUL-terminated byte string
/// for the duration of this call.
#[no_mangle]
pub unsafe extern "C" fn lithe_core_execute_json(request: *const c_char) -> *mut c_char {
    if request.is_null() {
        return response_pointer(
            r#"{"id":null,"ok":false,"error":{"code":"invalid_request","message":"Request pointer is null"}}"#,
        );
    }
    let request = CStr::from_ptr(request).to_string_lossy();
    response_pointer(&crate::execute_json(&request))
}

/// Executes a request over borrowed UTF-8 text without a JSON copy of the source.
/// Uses the ordinary dispatcher, request trace, cancellation and response envelope.
/// Core never retains the source pointer. The caller releases the returned string
/// exactly once using [`lithe_core_free_string`].
///
/// # Safety
/// `request` follows [`lithe_core_execute_json`]. `bytes` points to `length` immutable,
/// readable bytes until this synchronous call returns, or is null for an empty input.
#[no_mangle]
pub unsafe extern "C" fn lithe_core_execute_document_json(
    request: *const c_char,
    bytes: *const u8,
    length: usize,
) -> *mut c_char {
    if request.is_null() {
        // SAFETY: The normal entry point explicitly accepts null requests.
        return lithe_core_execute_json(request);
    }
    let source = if length == 0 {
        Ok("")
    } else if bytes.is_null() || length > 64 * 1024 * 1024 {
        Err(())
    } else {
        // SAFETY: The caller guarantees this non-null slice remains readable and immutable.
        std::str::from_utf8(std::slice::from_raw_parts(bytes, length)).map_err(|_| ())
    };
    match source {
        Ok(text) => {
            // SAFETY: The request is a readable NUL-terminated string for this call.
            let request = CStr::from_ptr(request).to_string_lossy();
            response_pointer(&super::dispatcher::execute_document_json(
                &request,
                Some(text),
            ))
        }
        Err(()) => response_pointer(
            r#"{"id":null,"ok":false,"error":{"code":"invalid_request","message":"Invalid editor source","details":"source_too_large_or_invalid"}}"#,
        ),
    }
}

/// Executes search or Markdown indexing over immutable chunks without flattening a document.
/// The reader and context are borrowed synchronously and are never retained.
/// The response is owned by the caller and released with `lithe_core_free_string`.
///
/// # Safety
/// `request` follows `lithe_core_execute_json`. `reader` must copy exactly the requested
/// available bytes into the writable buffer, or return zero on failure. Its context must
/// remain valid until this call returns; callbacks must not unwind or mutate the snapshot.
#[no_mangle]
pub unsafe extern "C" fn lithe_core_execute_chunked_document_json(
    request: *const c_char,
    length: usize,
    reader: Option<unsafe extern "C" fn(usize, *mut u8, usize, *mut std::ffi::c_void) -> usize>,
    context: *mut std::ffi::c_void,
) -> *mut c_char {
    if request.is_null() {
        // SAFETY: The ordinary entry point accepts a null request.
        return lithe_core_execute_json(request);
    }
    struct Borrowed {
        length: usize,
        reader: unsafe extern "C" fn(usize, *mut u8, usize, *mut std::ffi::c_void) -> usize,
        context: *mut std::ffi::c_void,
    }
    impl lithe_editor::find_stream::Source for Borrowed {
        fn len(&self) -> usize {
            self.length
        }
        fn read(&self, offset: usize, buffer: &mut [u8]) -> usize {
            // SAFETY: The host owns the context and immutable snapshot until return;
            // buffer is writable for this callback's entire synchronous lifetime.
            unsafe { (self.reader)(offset, buffer.as_mut_ptr(), buffer.len(), self.context) }
        }
    }
    let Some(reader) = reader else {
        return response_pointer(
            r#"{"ok":false,"error":{"code":"invalid_request","message":"Missing document reader","details":"missing_document"}}"#,
        );
    };
    let source = Borrowed {
        length,
        reader,
        context,
    };
    // SAFETY: The caller supplies a readable, NUL-terminated request for this call.
    let request = CStr::from_ptr(request).to_string_lossy();
    response_pointer(&super::dispatcher::execute_source_json(
        &request,
        Some(super::dispatcher::Document::Chunks(&source)),
    ))
}

/// Requests cooperative cancellation of an in-flight operation. The call is
/// thread-safe and returns 1 when an active operation was found.
///
/// # Safety
///
/// `operation_id` must be null or point to a readable, NUL-terminated byte
/// string for the duration of this call.
#[no_mangle]
pub unsafe extern "C" fn lithe_core_cancel(operation_id: *const c_char) -> i32 {
    if operation_id.is_null() {
        return 0;
    }
    let operation_id = CStr::from_ptr(operation_id).to_string_lossy();
    crate::cancel_operation(&operation_id) as i32
}

/// Releases a string returned by a Core C ABI function.
///
/// # Safety
///
/// `value` must be null or a pointer returned by this library that has not
/// already been freed. Static pointers such as [`lithe_core_version`] are not
/// owned strings and must not be passed here.
#[no_mangle]
pub unsafe extern "C" fn lithe_core_free_string(value: *mut c_char) {
    if !value.is_null() {
        drop(CString::from_raw(value));
    }
}

fn response_pointer(value: &str) -> *mut c_char {
    CString::new(value)
        .unwrap_or_else(|_| CString::new("{\"id\":null,\"ok\":false}").expect("fallback is valid"))
        .into_raw()
}

/// Executes JSON with request-scoped Git diagnostics and Agent install progress. Each event string
/// is borrowed only during the callback; the response uses the normal ownership.
///
/// # Safety
///
/// `request` follows `lithe_core_execute_json`'s contract. `callback` must not
/// unwind, and `context` must remain valid until this synchronous call returns.
/// Callbacks run serially on the calling thread and must copy retained strings.
#[no_mangle]
pub unsafe extern "C" fn lithe_core_execute_json_with_events(
    request: *const c_char,
    callback: Option<unsafe extern "C" fn(*const c_char, *mut std::ffi::c_void)>,
    context: *mut std::ffi::c_void,
) -> *mut c_char {
    let Some(callback) = callback else {
        return lithe_core_execute_json(request);
    };
    if request.is_null() {
        return lithe_core_execute_json(request);
    }
    let request = CStr::from_ptr(request).to_string_lossy();
    // The callback is scoped to this synchronous call, never a worker thread.
    let context_address = context as usize;
    let sink = std::sync::Arc::new(move |event: &str| {
        if let Ok(event) = CString::new(event) {
            callback(event.as_ptr(), context_address as *mut std::ffi::c_void);
        }
    });
    response_pointer(&crate::execute_json_with_events(&request, sink))
}

/// Installs the host log writer's callback for pending Core diagnostic facts,
/// replacing any earlier writer. Core calls it at most once per drain cycle,
/// after a fact or overflow count is queued, so the host can schedule its
/// existing drain instead of polling. A null callback is ignored.
///
/// # Safety
///
/// `callback` may run on any Core thread, must not unwind, and must not call
/// back into Core synchronously; it should only schedule host work. `context`
/// is passed back unchanged and must remain valid until
/// [`lithe_core_remove_log_waker`] returns for it or another install replaces it.
#[no_mangle]
pub unsafe extern "C" fn lithe_core_install_log_waker(
    callback: Option<unsafe extern "C" fn(*mut std::ffi::c_void)>,
    context: *mut std::ffi::c_void,
) {
    if let Some(callback) = callback {
        lithe_diagnostics::core_events::install_waker(callback, context as usize);
    }
}

/// Removes the log waker installed with `context`. Returns 1 when it was the
/// current waker. After return, Core never invokes the callback with `context`,
/// so the host may release it.
#[no_mangle]
pub extern "C" fn lithe_core_remove_log_waker(context: *mut std::ffi::c_void) -> i32 {
    lithe_diagnostics::core_events::remove_waker(context as usize) as i32
}

/// Runs the native authentication helper without initializing the application.
///
/// # Safety
/// `prompt` must be a readable NUL-terminated string for this synchronous call.
#[no_mangle]
pub unsafe extern "C" fn lithe_core_git_askpass(prompt: *const c_char) -> i32 {
    if prompt.is_null() {
        return 1;
    }
    crate::git_askpass_main(&CStr::from_ptr(prompt).to_string_lossy())
}

#[cfg(test)]
mod text_content_tests {
    use super::lithe_core_is_plain_text;

    #[test]
    fn decoded_text_contract_matches_c_abi_and_json() {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../fixtures/editor/text-content-v1.json"
        ))
        .unwrap();
        for case in fixture["cases"].as_array().unwrap() {
            let text = case["text"].as_str().unwrap();
            let expected = case["isPlainText"].as_bool().unwrap();
            assert_eq!(
                unsafe { lithe_core_is_plain_text(text.as_ptr(), text.len()) },
                i32::from(expected),
                "{}",
                case["name"]
            );
            let request = serde_json::json!({ "command": "document.classifyText", "payload": { "text": text } });
            let response: serde_json::Value =
                serde_json::from_str(&crate::execute_json(&request.to_string())).unwrap();
            assert_eq!(
                response["data"]["isPlainText"], expected,
                "{}",
                case["name"]
            );
        }
    }

    #[test]
    fn invalid_utf8_is_not_silently_replaced() {
        let bytes = [0xff, 0xfe];
        assert_eq!(
            unsafe { lithe_core_is_plain_text(bytes.as_ptr(), bytes.len()) },
            -1
        );
        assert_eq!(unsafe { lithe_core_is_plain_text(std::ptr::null(), 1) }, -1);
        assert_eq!(unsafe { lithe_core_is_plain_text(std::ptr::null(), 0) }, 1);
        let response: serde_json::Value = serde_json::from_str(&crate::execute_json(
            r#"{"command":"document.classifyText","payload":{"text":1}}"#,
        ))
        .unwrap();
        assert_eq!(response["error"]["code"], "invalid_request");
    }
}

#[cfg(test)]
mod editor_essentials_tests {
    use super::*;
    use serde_json::{json, Value};

    #[test]
    fn first_line_match_abi_matches_shared_vectors() {
        let fixture: Value = serde_json::from_str(include_str!(
            "../../../../fixtures/plugins/first-line-match-v1.json"
        ))
        .unwrap();
        for case in fixture["cases"].as_array().unwrap() {
            let request = CString::new(
                json!({
                    "id": case["name"],
                    "command": fixture["command"],
                    "payload": case["payload"]
                })
                .to_string(),
            )
            .unwrap();
            let pointer = unsafe { lithe_core_execute_json(request.as_ptr()) };
            assert!(!pointer.is_null());
            let response = unsafe { serde_json::from_slice(CStr::from_ptr(pointer).to_bytes()) };
            unsafe { lithe_core_free_string(pointer) };
            let response: Value = response.unwrap();
            if case["errorCode"].is_string() {
                assert_eq!(response["id"], case["name"]);
                assert_eq!(response["ok"], false, "{response}");
                assert_eq!(response["error"]["code"], case["errorCode"]);
            } else {
                assert_eq!(response, case["expected"], "{}", case["name"]);
            }
        }
    }

    #[test]
    fn borrowed_document_abi_matches_shared_vectors() {
        let fixture: Value = serde_json::from_str(include_str!(
            "../../../../fixtures/editor/ide-essentials-v1.json"
        ))
        .unwrap();
        for case in fixture["cases"].as_array().unwrap() {
            let request = CString::new(
                json!({"command":case["command"],"payload":case["payload"]}).to_string(),
            )
            .unwrap();
            let document = case["document"].as_str().unwrap_or("");
            let pointer = unsafe {
                lithe_core_execute_document_json(
                    request.as_ptr(),
                    document.as_ptr(),
                    document.len(),
                )
            };
            let response: Value =
                unsafe { serde_json::from_str(CStr::from_ptr(pointer).to_str().unwrap()).unwrap() };
            unsafe { lithe_core_free_string(pointer) };
            if let Some(error_code) = case["errorCode"].as_str() {
                assert_eq!(response["ok"], false, "{}: {response}", case["name"]);
                assert_eq!(response["error"]["code"], error_code, "{}", case["name"]);
                assert_eq!(
                    response["error"]["details"], case["errorDetails"],
                    "{}",
                    case["name"]
                );
            } else {
                assert_eq!(response["ok"], true, "{}: {response}", case["name"]);
                assert_eq!(response["data"], case["expected"], "{}", case["name"]);
            }
        }
    }
    #[test]
    fn borrowed_document_rejects_invalid_pointer_and_utf8_without_replacement() {
        let request = CString::new(r#"{"command":"editor.find","payload":{"query":"a"}}"#).unwrap();
        let invalid = [0xff];
        for (data, len) in [(std::ptr::null(), 1), (invalid.as_ptr(), 1)] {
            let pointer = unsafe { lithe_core_execute_document_json(request.as_ptr(), data, len) };
            let response: Value =
                unsafe { serde_json::from_str(CStr::from_ptr(pointer).to_str().unwrap()).unwrap() };
            unsafe { lithe_core_free_string(pointer) };
            assert_eq!(response["error"]["code"], "invalid_request");
        }
    }
}

#[cfg(test)]
mod chunked_document_tests {
    use super::*;
    use serde_json::{json, Value};

    unsafe extern "C" fn read_text(
        at: usize,
        buffer: *mut u8,
        length: usize,
        context: *mut std::ffi::c_void,
    ) -> usize {
        // SAFETY: Tests keep the immutable string alive until the synchronous call returns.
        let source = unsafe { &*(context as *const String) };
        assert!(length <= 8 * 1024 * 1024);
        if at + length > source.len() {
            return 0;
        }
        // SAFETY: Core gives a writable buffer of length bytes and the range above is checked.
        unsafe { std::ptr::copy_nonoverlapping(source.as_ptr().add(at), buffer, length) };
        length
    }

    fn response(request: &str, source: &String, reader: bool) -> Value {
        let request = CString::new(request).unwrap();
        // SAFETY: All pointers and the reader are scoped to this synchronous request.
        let pointer = unsafe {
            lithe_core_execute_chunked_document_json(
                request.as_ptr(),
                source.len(),
                reader.then_some(read_text),
                source as *const _ as *mut _,
            )
        };
        let result =
            unsafe { serde_json::from_str(CStr::from_ptr(pointer).to_str().unwrap()).unwrap() };
        unsafe { lithe_core_free_string(pointer) };
        result
    }

    #[test]
    fn markdown_window_ranges_match_the_native_preview_fixture() {
        let fixture: Value = serde_json::from_str(include_str!(
            "../../../../fixtures/editor/markdown-window-cuts-v1.json"
        ))
        .unwrap();
        let source = format!(
            "{}{}{}",
            fixture["prefix"].as_str().unwrap(),
            "x".repeat(fixture["fill"].as_u64().unwrap() as usize),
            fixture["suffix"].as_str().unwrap()
        );
        let request = json!({"command":fixture["command"], "payload":{}});
        let result = response(&request.to_string(), &source, true);
        assert_eq!(result["data"], fixture["expected"], "{result}");
    }

    #[test]
    fn chunked_abi_matches_shared_vectors_and_preserves_envelope() {
        let fixture: Value = serde_json::from_str(include_str!(
            "../../../../fixtures/editor/find-chunks-v1.json"
        ))
        .unwrap();
        for case in fixture["cases"].as_array().unwrap() {
            let request =
                json!({"id":case["name"],"command":"editor.find","payload":case["payload"]});
            let result = response(
                &request.to_string(),
                &case["document"].as_str().unwrap().to_owned(),
                true,
            );
            assert_eq!(result["id"], case["name"]);
            if case["errorCode"].is_string() {
                assert_eq!(result["ok"], false, "{result}");
                assert_eq!(result["error"]["code"], case["errorCode"]);
                assert_eq!(result["error"]["details"], case["errorDetails"]);
            } else {
                assert_eq!(result["ok"], true, "{result}");
                assert_eq!(result["data"], case["expected"], "{}", case["name"]);
            }
        }
    }

    #[test]
    fn chunked_abi_rejects_missing_reader_and_unrelated_commands() {
        let result = response(
            r#"{"command":"editor.find","payload":{"query":"x"}}"#,
            &"x".into(),
            false,
        );
        assert_eq!(result["error"]["details"], "missing_document");
        let result = response(
            r#"{"id":"unrelated","command":"editor.preferences.resolve","payload":{}}"#,
            &String::new(),
            true,
        );
        assert_eq!(result["id"], "unrelated");
        assert_eq!(result["error"]["details"], "unsupported_document_command");
        let pointer = unsafe {
            lithe_core_execute_chunked_document_json(
                std::ptr::null(),
                0,
                None,
                std::ptr::null_mut(),
            )
        };
        let result: Value =
            unsafe { serde_json::from_str(CStr::from_ptr(pointer).to_str().unwrap()).unwrap() };
        unsafe { lithe_core_free_string(pointer) };
        assert_eq!(result["ok"], false);
    }
}
