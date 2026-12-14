use std::path::Path;
use std::process::{self, Command};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

static STOP: AtomicBool = AtomicBool::new(false);

// Unix SIGTERM has value 15 on the platforms supported by this fixture.
extern "C" {
    fn signal(sig: i32, handler: extern "C" fn(i32));
}

extern "C" fn stop(_: i32) {
    STOP.store(true, Ordering::Relaxed);
}

fn main() {
    let args: Vec<_> = std::env::args().collect();
    let exe = Path::new(&args[0]);
    if args[1] == "descendant" {
        unsafe { signal(15, stop) };
        let repo = Path::new(&args[2]);
        let lifetime = std::fs::File::create(repo.join("child-lifetime")).unwrap();
        lifetime.lock().unwrap();
        std::fs::write(repo.join("child-ready"), "").unwrap();
        while !repo.join("child-may-exit").exists() {
            std::thread::sleep(Duration::from_millis(10));
        }
    } else if exe.ends_with("adapter") {
        assert_eq!(&args[1], "verify");
        assert_eq!(&args[3], "--");
        let repo = Path::new(&args[2]);
        if repo.join("wait-for-slot").exists() {
            let lifetime = std::fs::File::create(repo.join("adapter-lifetime")).unwrap();
            lifetime.lock().unwrap();
            std::fs::write(repo.join("adapter-waiting"), "").unwrap();
            loop {
                std::thread::park();
            }
        }
        std::fs::write(repo.join("slot-held"), "").unwrap();
        let status = Command::new(&args[4]).args(&args[5..]).status().unwrap();
        let lifetime = std::fs::OpenOptions::new()
            .write(true)
            .open(repo.join("child-lifetime"))
            .unwrap();
        let state = lifetime.try_lock().is_err().to_string();
        std::fs::remove_file(repo.join("slot-held")).unwrap();
        let result = repo.join("slot-result");
        std::fs::write(&result, state).unwrap();
        std::fs::rename(result, repo.join("slot-released")).unwrap();
        process::exit(status.code().unwrap_or(1));
    } else {
        unsafe { signal(15, stop) };
        let repo = &args[args.iter().position(|arg| arg == "--repo").unwrap() + 1];
        let _child = Command::new(exe).args(["descendant", repo]).spawn().unwrap();
        while !STOP.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(10));
        }
        std::fs::write(Path::new(repo).join("parent-stopping"), "").unwrap();
    }
}
