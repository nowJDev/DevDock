// 수동 데몬 확인이 기존 관측 뒤에 실행되는지 검증한다.
use devdock_core::runtime::PollGate;
use std::{sync::mpsc, thread, time::Duration};

#[test]
fn manual_poll_waits_for_a_running_observation() {
    let gate = PollGate::default();
    let running = gate.try_acquire().unwrap();
    thread::scope(|scope| {
        let (started, ready) = mpsc::channel();
        let gate = &gate;
        let manual = scope.spawn(move || {
            started.send(()).unwrap();
            gate.acquire_for(Duration::from_secs(1)).is_some()
        });
        ready.recv().unwrap();
        assert!(gate.acquire_for(Duration::from_millis(1)).is_none());
        drop(running);
        assert!(manual.join().unwrap());
    });
}