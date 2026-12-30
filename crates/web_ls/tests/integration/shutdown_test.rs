use std::sync::{Arc, Mutex};
use std::time::Duration;

use tsrs_lsproto::{self as lsproto, Error, RequestMessage};

use crate::lsptestutil::{acknowledge_registrations, new_lsp_client, test_server_options};

#[test]
fn only_exit_after_shutdown_is_successful() {
    exit_result(true).unwrap();
    assert!(exit_result(false).is_err());
}

fn exit_result(shutdown: bool) -> Result<(), Error> {
    let mut options = test_server_options("/p", &[]);
    options.extension = Some(web_ls::WebExtension::new());
    let (client, mut close) = new_lsp_client(options, Some(acknowledge_registrations()));
    let exit_errors = Arc::new(Mutex::new(Vec::new()));
    let captured = Arc::clone(&exit_errors);
    *client.on_server_notification.lock().unwrap() = Some(Box::new(move |req| {
        if req.method == lsproto::WINDOW_LOG_MESSAGE_INFO.method {
            let log = req.unmarshal_params::<lsproto::LogMessageParams>().unwrap();
            if log.type_ == lsproto::MessageType::ERROR && log.message.contains("exit") {
                captured.lock().unwrap().push(log.message);
            }
        }
    }));
    let init = client.send_raw_request(
        lsproto::Method::INITIALIZE,
        r#"{"processId":null,"rootUri":"file:///p","capabilities":{}}"#,
    );
    assert!(init.error.is_none());
    client.send_notification(lsproto::INITIALIZED_INFO, lsproto::InitializedParams::default());
    client.server.init_complete().wait();
    if shutdown {
        let (response, _) = client.send_request(lsproto::SHUTDOWN_INFO, lsproto::NoParams);
        assert!(response.error.is_none(), "{:?}", response.error);
    }
    client.write_msg(
        &RequestMessage { method: lsproto::EXIT_INFO.method, ..Default::default() }.message(),
    );

    // Keep the input pipe open until the server returns. Closing it would also signal EOF.
    let server = close.threads.remove(0);
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while !server.is_finished() && std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(server.is_finished(), "server did not exit");
    let result = server.join().unwrap();
    close.close().unwrap();
    if shutdown {
        assert_eq!(*exit_errors.lock().unwrap(), Vec::<String>::new());
    }
    result
}
