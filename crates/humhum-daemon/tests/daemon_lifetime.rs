use std::io::Write;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

struct TestProcess(Child);

impl Drop for TestProcess {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn a_desktop_owned_daemon_exits_when_its_owner_pipe_closes() {
    let directory = tempfile::tempdir().unwrap();
    let discovery = directory.path().join("runtime/daemon.json");
    let mut process = TestProcess(
        Command::new(env!("CARGO_BIN_EXE_humhum-daemon"))
            .args([
                "--headless",
                "--addr",
                "127.0.0.1:0",
                "--http-addr",
                "none",
                "--parent-stdin",
            ])
            .arg("--config-dir")
            .arg(directory.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap(),
    );
    assert!(!discovery.exists());
    let mut owner = process.0.stdin.take().unwrap();
    owner.write_all(&[1]).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    let record = loop {
        if let Ok(record) = std::fs::read(&discovery)
            && let Ok(record) = serde_json::from_slice::<humhum_api::DaemonDiscoveryInfo>(&record)
        {
            break record;
        }
        assert!(
            process.0.try_wait().unwrap().is_none(),
            "daemon exited before startup"
        );
        assert!(
            Instant::now() < deadline,
            "daemon did not become discoverable"
        );
        std::thread::sleep(Duration::from_millis(25));
    };
    assert_eq!(record.pid, process.0.id());

    drop(owner);
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(exit) = process.0.try_wait().unwrap() {
            assert!(exit.success(), "daemon exited with {exit}");
            break;
        }
        assert!(
            Instant::now() < deadline,
            "daemon survived owner pipe closure"
        );
        std::thread::sleep(Duration::from_millis(25));
    }
    assert!(!discovery.exists());
}
