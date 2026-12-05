use super::*;

fn sample(pairs: &[(&str, i64)]) -> Sample {
    let mut s = Sample::default();
    for (n, v) in pairs {
        s.set(n, *v);
    }
    s
}

#[test]
fn component_and_unit_series_are_known_and_others_are_not() {
    assert_eq!(component("cpu.busy_ms").unwrap().class, Class::Counter);
    assert_eq!(component("unit.3.mem_kib").unwrap().name, "unit.3.mem_kib");
    assert!(component("unit.3.bogus").is_none());
    assert!(component("unit..cpu_ms").is_none());
    assert!(component("x.fleet.vm_cores").is_none());
}

#[test]
fn reports_carry_only_what_changed() {
    let mut r = Reporter::new(5_000);
    let o = r.observe(
        100,
        &sample(&[("cpu.busy_ms", 10), ("mem.avail_kib", 1_000_000)]),
    );
    let rep = o.report.unwrap();
    assert_eq!(rep.seq, 1);
    assert_eq!(rep.i, vec![0, 1]);
    assert!(o.table_grew);
    assert_eq!(r.table().series()[0].name, "cpu.busy_ms");

    // A counter moves; a gauge moves less than its quantum.
    let o = r.observe(
        101,
        &sample(&[("cpu.busy_ms", 20), ("mem.avail_kib", 1_000_100)]),
    );
    let rep = o.report.unwrap();
    assert_eq!((rep.i, rep.v), (vec![0], vec![20]));
    assert_eq!(o.values, vec![(0, 20), (1, 1_000_100)]);
    assert!(!o.table_grew);

    // The gauge passes its quantum measured from the value last SENT.
    let o = r.observe(
        102,
        &sample(&[
            ("cpu.busy_ms", 20),
            ("mem.avail_kib", 1_000_000 + 16 * 1024),
        ]),
    );
    assert_eq!(o.report.unwrap().i, vec![1]);
}

#[test]
fn a_still_node_sends_nothing_then_one_empty_report_after_quiet() {
    let mut r = Reporter::new(5_000);
    r.observe(0, &sample(&[("cpu.online_m", 4_000)]));
    for t in 1..5 {
        assert!(
            r.observe(t, &sample(&[("cpu.online_m", 4_000)]))
                .report
                .is_none()
        );
    }
    let rep = r
        .observe(5, &sample(&[("cpu.online_m", 4_000)]))
        .report
        .unwrap();
    assert!(rep.i.is_empty() && rep.v.is_empty());
    assert_eq!(rep.seq, 2);
}

#[test]
fn an_unknown_series_is_left_out_and_a_declared_one_is_appended() {
    let mut r = Reporter::new(5_000);
    let mut s = sample(&[("cpu.busy_ms", 1), ("mystery", 5), ("x.fleet.vm_m", 7)]);
    let o = r.observe(0, &s);
    assert_eq!(
        o.unknown,
        vec!["mystery".to_owned(), "x.fleet.vm_m".to_owned()]
    );
    let before = r.table().clone();
    s.declare(Series::new("x.fleet.vm_m", "m", Class::Gauge, 1));
    let o = r.observe(1, &s);
    assert!(o.table_grew);
    assert!(r.table().extends(&before));
    assert_ne!(r.table().id(), before.id());
}

#[test]
fn the_receiver_follows_and_asks_sync_on_a_gap_or_unknown_table() {
    let mut tx = Reporter::new(5_000);
    let mut rx = ReportReceiver::default();
    let r1 = tx
        .observe(0, &sample(&[("cpu.busy_ms", 1)]))
        .report
        .unwrap();
    assert_eq!(rx.on_report(&r1), Received::NeedSync);
    rx.on_sync(&tx.sync(0)).unwrap();
    let r2 = tx
        .observe(1, &sample(&[("cpu.busy_ms", 2)]))
        .report
        .unwrap();
    assert_eq!(rx.on_report(&r2), Received::Applied(vec![(0, 2)]));
    assert_eq!(rx.on_report(&r2), Received::Stale);
    let _lost = tx
        .observe(2, &sample(&[("cpu.busy_ms", 3)]))
        .report
        .unwrap();
    let r4 = tx
        .observe(3, &sample(&[("cpu.busy_ms", 4)]))
        .report
        .unwrap();
    assert_eq!(rx.on_report(&r4), Received::NeedSync);
    rx.on_sync(&tx.sync(3)).unwrap();
    assert_eq!(rx.value(0), Some(4));
    // A new series changes the table id: the receiver asks again.
    let r5 = tx
        .observe(4, &sample(&[("cpu.busy_ms", 5), ("net.rx_kib", 9)]))
        .report
        .unwrap();
    assert_eq!(rx.on_report(&r5), Received::NeedSync);
    // A forged sync whose series do not hash to its id is refused.
    let mut forged = tx.sync(4);
    forged.series[0].quantum = 99;
    assert_eq!(rx.on_sync(&forged), Err(SyncError::TableMismatch));
}

#[test]
fn report_bodies_are_canonical_cbor_and_round_trip() {
    let mut tx = Reporter::new(5_000);
    let rep = tx
        .observe(7, &sample(&[("cpu.busy_ms", -1), ("disk.free_kib", 5)]))
        .report
        .unwrap();
    let bytes = fauna_cbor::encode_canonical(&rep).unwrap();
    let back: Report = fauna_cbor::decode_strict(&bytes).unwrap();
    assert_eq!(back, rep);
    // `table` is a byte string of 8 (major type 2, length 8: 0x48).
    let mut want = vec![0x48];
    want.extend_from_slice(&rep.table);
    assert!(bytes.windows(9).any(|w| w == want.as_slice()));
    let sync = tx.sync(7);
    let bytes = fauna_cbor::encode_canonical(&sync).unwrap();
    let back: ReportSync = fauna_cbor::decode_strict(&bytes).unwrap();
    assert_eq!(back, sync);
    // The series table's class is text.
    let t = fauna_cbor::encode_canonical(&tx.table().series()[0]).unwrap();
    assert!(t.windows(7).any(|w| w == b"counter"));
}

#[test]
fn conditions_become_series_and_tick_lateness_is_ppm() {
    let mut s = Sample::default();
    Conditions {
        mains: Some(false),
        battery_ppm: Some(2_000_000),
        away: Some(true),
        ..Default::default()
    }
    .apply(&mut s);
    assert_eq!(s.get("power.mains"), Some(0));
    assert_eq!(s.get("power.battery_ppm"), Some(1_000_000));
    assert_eq!(s.get("cond.away"), Some(1));
    assert_eq!(s.get("net.unmetered"), None);
    assert_eq!(tick_lateness_ppm(1_000, 1_250), 250_000);
    assert_eq!(tick_lateness_ppm(1_000, 900), 0);
    assert_eq!(tick_lateness_ppm(1_000, 9_000), 1_000_000);
}

#[test]
fn a_queue_becomes_the_share_of_the_last_ten_seconds_it_held_a_waiter() {
    let mut q = QueueShare::default();
    assert_eq!(q.push(true), 1_000_000);
    assert_eq!(q.push(false), 500_000);
    for _ in 0..8 {
        q.push(false);
    }
    // Ten samples held, one of them waited.
    assert_eq!(q.push(false), 0);
    let mut q = QueueShare::default();
    for k in 0..24 {
        q.push(k % 5 == 0);
    }
    // The 25th second (k = 24, no waiter): seconds 15 and 20 of the last ten
    // waited.
    assert_eq!(q.push(false), 200_000);
    for _ in 0..QueueShare::WINDOW {
        q.push(true);
    }
    assert_eq!(q.push(true), 1_000_000);
}
