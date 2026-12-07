// Times the slot store on a workload of small JSON records. Prints the times as JSON on stdout:
//   cargo run --release --example bench_store <records> <dir>
use std::time::Instant;

use starlingdb::Result;
use starlingdb::slots::SlotStore;

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        [records, dir] => bench(records.parse().expect("records is a number"), dir),
        _ => {
            eprintln!("usage: bench_store <records> <dir>");
            std::process::exit(2);
        }
    }
}

fn bench(record_count: u64, dir: &str) -> Result<()> {
    const UPDATE_COUNT: u64 = 1000;
    const READ_COUNT: u64 = 10_000;
    let path = format!("{dir}/bench.starling");
    let key_of = |i: u64| format!("notes/{i:07}");
    let value_of = |i: u64, version: u64| {
        format!(
            r#"{{"title":{{"stamp":[{version},"laptop"],"json":"note {i}"}},"body":{{"stamp":[{version},"laptop"],"json":"{}"}}}}"#,
            "x".repeat(60)
        )
    };
    let mut seed: u64 = 1;
    let mut random_index = || {
        seed = seed * 48271 % 2147483647;
        seed % record_count
    };
    let time = |run: &mut dyn FnMut() -> Result<()>| -> Result<f64> {
        let start = Instant::now();
        run()?;
        Ok(start.elapsed().as_secs_f64() * 1000.0)
    };
    let size = || std::fs::metadata(&path).map(|metadata| metadata.len());

    let mut store = None;
    let open_ms = time(&mut || {
        store = Some(SlotStore::open(&path)?);
        Ok(())
    })?;
    let mut store = store.expect("opened above");
    let load_ms = time(&mut || {
        let mut tx = store.begin();
        for i in 0..record_count {
            tx.put(&key_of(i), &value_of(i, 0))?;
        }
        tx.commit()
    })?;
    let loaded_bytes = size()?;
    let update_ms = time(&mut || {
        for version in 1..=UPDATE_COUNT {
            let i = random_index();
            let mut tx = store.begin();
            tx.put(&key_of(i), &value_of(i, version))?;
            tx.commit()?;
        }
        Ok(())
    })?;
    let updated_bytes = size()?;
    let get_ms = time(&mut || {
        for _ in 0..READ_COUNT {
            let i = random_index();
            store.begin().get(&key_of(i))?;
        }
        Ok(())
    })?;
    let scan_all_ms = time(&mut || store.begin().range(Some("notes/"), Some("notes0")).map(drop))?;
    let scan100_ms = time(&mut || {
        for _ in 0..100 {
            let start = random_index();
            store.begin().range(Some(&key_of(start)), Some(&key_of(start + 100)))?;
        }
        Ok(())
    })?;
    let mut store = Some(store);
    let reopen_ms = time(&mut || {
        store.take().expect("open").close()?;
        let mut reopened = SlotStore::open(&path)?;
        reopened.begin().get(&key_of(0))?;
        store = Some(reopened);
        Ok(())
    })?;
    store.expect("reopened above").close()?;
    println!(
        r#"{{"openMs":{open_ms},"loadMs":{load_ms},"loadedBytes":{loaded_bytes},"updateMs":{update_ms},"updatedBytes":{updated_bytes},"getMs":{get_ms},"scanAllMs":{scan_all_ms},"scan100Ms":{scan100_ms},"reopenMs":{reopen_ms}}}"#
    );
    Ok(())
}
