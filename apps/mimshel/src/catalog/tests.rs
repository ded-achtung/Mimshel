use super::*;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::time::{Duration, Instant};

fn local_page(local: Vec<String>) -> (Session, Picker) {
    let lang = Language::Ru;
    let category = catalog::Category::Local;
    let mut view = Picker::new(lang, false);
    view.browse(category);
    let mut session = Session {
        network: Network::default(),
        selection: Network::default(),
        cached: None,
        motion: None,
        imported: None,
        query: Query {
            lang,
            category,
            text: String::new(),
        },
        catalog: feed::Catalog::default(),
        previews: VecDeque::new(),
        local,
    };
    session.catalog.append(
        feed::fetch(
            &session.query,
            Some(session.local.clone()),
            feed::Cursors::default(),
            None,
            &AtomicBool::new(false),
        )
        .unwrap(),
    );
    (session, view)
}

#[test]
fn replacing_a_page_cancels_and_reaps_the_old_decoder() {
    // Change HOME and PATH only in the isolated child.
    if std::env::var_os("MIMSHEL_TEST_DECODER").is_none() {
        let home = tempfile::tempdir().unwrap();
        let decoder = home.path().join("ffmpeg");
        fs::write(
            &decoder,
            "#!/bin/sh\necho $$ > \"$HOME/running\"\nexec /bin/sleep 1.5\n",
        )
        .unwrap();
        fs::set_permissions(&decoder, fs::Permissions::from_mode(0o700)).unwrap();
        assert!(
            Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "catalog::tests::replacing_a_page_cancels_and_reaps_the_old_decoder",
                    "--nocapture"
                ])
                .env_clear()
                .env("MIMSHEL_TEST_DECODER", "1")
                .env("PATH", home.path())
                .env("HOME", home.path())
                .status()
                .unwrap()
                .success()
        );
        return;
    }
    let home = std::path::PathBuf::from(std::env::var_os("HOME").unwrap());
    let movie = home.join("sample.mp4");
    fs::write(&movie, "test").unwrap();
    let (mut session, mut view) = local_page(vec![movie.display().to_string()]);
    let (tx, rx) = mpsc::channel();
    session.show(&mut view, &tx, 1);
    let start = Instant::now();
    let pid = loop {
        if let Ok(pid) = fs::read_to_string(home.join("running"))
            && !pid.trim().is_empty()
        {
            break pid;
        }
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(5));
    };
    let start = Instant::now();
    session.load(&mut view, &tx, 1, None);
    eprintln!("page change {:?}", start.elapsed());
    assert!(start.elapsed() < Duration::from_millis(500));
    assert!(matches!(
        rx.recv_timeout(Duration::from_secs(1)),
        Ok(Msg::Results(..))
    ));
    assert!(!std::path::Path::new(&format!("/proc/{}", pid.trim())).exists());
}

#[test]
fn only_the_latest_request_runs_after_a_busy_worker() {
    let mut jobs = Network::default();
    let (tx, _) = mpsc::channel();
    let (started, ready) = mpsc::channel();
    let (release, wait) = mpsc::channel();
    let (done, result) = mpsc::channel();
    jobs.start(&tx, move |_, _| {
        started.send(()).unwrap();
        wait.recv_timeout(Duration::from_secs(2)).unwrap();
        Ok(())
    });
    ready.recv_timeout(Duration::from_secs(2)).unwrap();
    for index in 0..50 {
        let done = done.clone();
        jobs.start(&tx, move |_, _| {
            done.send(index).unwrap();
            Ok(())
        });
    }
    release.send(()).unwrap();
    assert_eq!(result.recv_timeout(Duration::from_secs(2)).unwrap(), 49);
    drop(jobs);
    assert!(result.try_recv().is_err());
}

#[test]
fn local_cards_reuse_small_frames_and_invalidate_a_replaced_file() {
    if Command::new("ffmpeg")
        .arg("-version")
        .stdout(Stdio::null())
        .status()
        .is_err()
    {
        return;
    }
    if std::env::var_os("MIMSHEL_TEST_CARDS").is_none() {
        let home = tempfile::tempdir().unwrap();
        assert!(
            Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "catalog::tests::local_cards_reuse_small_frames_and_invalidate_a_replaced_file",
                    "--nocapture"
                ])
                .env_clear()
                .env("MIMSHEL_TEST_CARDS", "1")
                .env("PATH", std::env::var_os("PATH").unwrap())
                .env("HOME", home.path())
                .status()
                .unwrap()
                .success()
        );
        assert!(!home.path().join(".local/share/mimshel/wallpapers").exists());
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    // Distinct frames are essential: the library collapses duplicate videos.
    assert!(
        Command::new("ffmpeg")
            .current_dir(dir.path())
            .args([
                "-nostdin",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=1920x1080:rate=1",
                "-frames:v",
                &catalog::PER_PAGE.to_string(),
                "-c:v",
                "mpeg4",
                "-threads",
                "1",
                "-g",
                "1",
                "-f",
                "segment",
                "-segment_time",
                "1",
                "-reset_timestamps",
                "1",
                "sample%d.mp4"
            ])
            .status()
            .unwrap()
            .success()
    );
    let paths = (0..catalog::PER_PAGE)
        .map(|i| {
            dir.path()
                .join(format!("sample{i}.mp4"))
                .display()
                .to_string()
        })
        .collect();
    let (mut session, mut view) = local_page(paths);
    assert_eq!(session.catalog.page(1).len(), catalog::PER_PAGE);
    let (tx, rx) = mpsc::channel();
    for pass in 0..2 {
        let start = Instant::now();
        session.show(&mut view, &tx, 1);
        for _ in 0..catalog::PER_PAGE {
            let Msg::Image(_, _, Some(key), image) =
                rx.recv_timeout(Duration::from_secs(10)).unwrap()
            else {
                panic!("missing local frame");
            };
            assert_eq!((image.width(), image.height()), (400, 225));
            if pass == 1 {
                assert!(
                    session
                        .previews
                        .iter()
                        .any(|(_, old)| Arc::ptr_eq(old, &image))
                );
            }
            session.remember(key, image);
        }
        eprintln!("local page {pass} {:?}", start.elapsed());
    }
    let path = &session.local[0];
    let key = local_key(path);
    let source = dir.path().join("replacement.mp4");
    fs::copy(path, &source).unwrap();
    fs::rename(&source, path).unwrap();
    assert_ne!(local_key(path), key);
    let frame = session.previews[0].1.clone();
    for i in 0..20 {
        session.remember(i.to_string(), frame.clone());
    }
    assert_eq!(session.previews.len(), 2 * catalog::PER_PAGE);
}
