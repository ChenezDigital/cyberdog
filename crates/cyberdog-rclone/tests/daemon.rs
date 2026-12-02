//! Runs against a real rclone when one is installed; skipped otherwise.

use cyberdog_rclone::{Daemon, Location, find_rclone};
use std::time::{Duration, Instant};

#[test]
fn local_round_trip() {
    let Some(bin) = find_rclone() else {
        eprintln!("rclone not installed: skipped");
        return;
    };
    let root = std::env::temp_dir().join(format!("cyberdog-it-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("src/sub")).unwrap();
    std::fs::write(root.join("src/a.txt"), b"hello").unwrap();
    std::fs::write(root.join("src/sub/b.txt"), b"world!").unwrap();
    let conf = root.join("rclone.conf");
    std::fs::write(&conf, "").unwrap();

    let d = Daemon::start(&bin, Some(&conf)).unwrap();
    let rc = d.rc();
    assert!(!d.version().is_empty());

    // A remote made through the API shows up and lists the disk.
    rc.create_remote("box", "alias", serde_json::json!({ "remote": root.to_str().unwrap() }).as_object().unwrap().clone()).unwrap();
    assert!(rc.remotes().unwrap().iter().any(|r| r.name == "box" && r.kind == "alias"));
    let mut names: Vec<_> = rc.list(&Location::new("box:", "src")).unwrap().into_iter().map(|e| (e.name, e.is_dir)).collect();
    names.sort();
    assert_eq!(names, vec![("a.txt".to_string(), false), ("sub".to_string(), true)]);

    // A directory copy runs as a job and finishes.
    let job = rc.start_dir(&Location::new("box:", "src"), &Location::local(&root.join("dst")), false).unwrap();
    let start = Instant::now();
    loop {
        let st = rc.job_status(job).unwrap();
        if st.finished {
            assert!(st.success, "{}", st.error);
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(20));
        std::thread::sleep(Duration::from_millis(100));
    }
    assert_eq!(std::fs::read(root.join("dst/sub/b.txt")).unwrap(), b"world!");

    // File move, mkdir, delete.
    let job = rc.start_file(&Location::local(&root.join("dst/a.txt")), &Location::local(&root.join("dst/moved.txt")), true).unwrap();
    while !rc.job_status(job).unwrap().finished {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(root.join("dst/moved.txt").exists() && !root.join("dst/a.txt").exists());
    rc.mkdir(&Location::new("box:", "made")).unwrap();
    assert!(root.join("made").is_dir());
    rc.purge(&Location::new("box:", "dst")).unwrap();
    assert!(!root.join("dst").exists());
    rc.delete_remote("box").unwrap();
    assert!(rc.remotes().unwrap().is_empty());
    assert!(!rc.providers().unwrap().is_empty());
    let err = rc.list(&Location::new("nope:", "")).unwrap_err();
    assert!(!err.to_string().is_empty());

    drop(d);
    std::fs::remove_dir_all(&root).unwrap();
}

/// A password kept out of rclone.conf reaches the remote through the connection string.
#[test]
fn secrets_stay_out_of_the_config() {
    let Some(bin) = find_rclone() else {
        eprintln!("rclone not installed: skipped");
        return;
    };
    let root = std::env::temp_dir().join(format!("cyberdog-secret-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("served")).unwrap();
    std::fs::write(root.join("served/hello.txt"), b"hi").unwrap();
    let conf = root.join("rclone.conf");
    std::fs::write(&conf, "").unwrap();
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let mut server = std::process::Command::new(&bin)
        .args(["serve", "webdav", root.join("served").to_str().unwrap(), "--addr", &format!("127.0.0.1:{port}"), "--user", "me", "--pass", "it's, a: secret"])
        .args(["--config", conf.to_str().unwrap()])
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let start = Instant::now();
    while std::net::TcpStream::connect(("127.0.0.1", port)).is_err() {
        assert!(start.elapsed() < Duration::from_secs(10), "webdav server did not start");
        std::thread::sleep(Duration::from_millis(50));
    }

    let d = Daemon::start(&bin, Some(&conf)).unwrap();
    let rc = d.rc();
    let params = serde_json::json!({ "url": format!("http://127.0.0.1:{port}"), "vendor": "other", "user": "me" });
    rc.create_remote("dav", "webdav", params.as_object().unwrap().clone()).unwrap();
    let at = Location::new("dav:", "");
    assert!(rc.list(&at).is_err(), "listing without the password should fail");

    rc.set_secrets("dav", &[cyberdog_rclone::Secret { key: "pass".into(), value: "it's, a: secret".into(), password: true }]).unwrap();
    assert!(rc.has_secrets("dav"));
    let names: Vec<_> = rc.list(&at).unwrap().into_iter().map(|e| e.name).collect();
    assert_eq!(names, vec!["hello.txt".to_string()]);
    assert!(!std::fs::read_to_string(&conf).unwrap().contains("pass"), "the password must not reach rclone.conf");

    let _ = server.kill();
    let _ = server.wait();
    drop(d);
    let _ = std::fs::remove_dir_all(&root);
}
