//! `GET /api/jobs/{id}/preview` on Parquet files that a real job downloaded.

use std::sync::Arc;
use std::time::{Duration, Instant};

use hgds_server::preview::{MAX_RUNNING, WORKER_MEMORY};
use hgds_server::storage::FsOp;
use parquet::basic::Compression;
use parquet::data_type::{ByteArray, ByteArrayType, DataType, DoubleType, Int32Type, Int64Type};
use parquet::file::properties::WriterProperties;
use parquet::file::writer::{SerializedFileWriter, SerializedRowGroupWriter};
use parquet::schema::parser::parse_message_type;
use serde_json::{Value, json};

use crate::api_app::{Api, status_json};
use crate::support::{DATASET, FakeFile, file};

const MAIN: &str = "data/train-00000-of-00001.parquet";
const WIDE: &str = "data/wide.parquet";
const BAD: &str = "data/bad.parquet";
const TEXT: &str = "notes.txt";
const DEEP: &str = "data/deep.parquet";
const WIDE_ROW: &str = "data/wide-row.parquet";
const HUGE: &str = "data/huge.parquet";
/// The server binary: a test is another program, so it cannot be the worker itself.
const SERVER: &str = env!("CARGO_BIN_EXE_hgds-server");
/// Rows per row group of [`MAIN`].
const GROUPS: [usize; 3] = [3, 3, 250];
const TS_MICROS: i64 = 1_700_000_000_000_000;
const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";

const MAIN_SCHEMA: &str = "
message schema {
  optional binary text (STRING);
  required int64 id;
  optional double score;
  optional binary image;
  optional group tags (LIST) { repeated group list { optional int32 element; } }
  optional group meta { required int32 a; optional binary b (STRING); }
  optional group attrs (MAP) {
    repeated group key_value { required binary key (STRING); optional int32 value; }
  }
  optional int64 ts (TIMESTAMP(MICROS,true));
  required int64 big;
}";

type Group<'a, 'b> = SerializedRowGroupWriter<'a, &'b mut Vec<u8>>;

/// Values, definition levels and repetition levels of one leaf column.
struct Leaf<T> {
    values: Vec<T>,
    def: Vec<i16>,
    rep: Vec<i16>,
}

impl<T> Leaf<T> {
    fn new() -> Self {
        Self {
            values: Vec::new(),
            def: Vec::new(),
            rep: Vec::new(),
        }
    }

    /// One slot: a value at `max_def`, else only the level.
    fn push(&mut self, value: Option<T>, def: i16, rep: i16) {
        self.values.extend(value);
        self.def.push(def);
        self.rep.push(rep);
    }
}

fn write<T: DataType>(group: &mut Group<'_, '_>, leaf: &Leaf<T::T>, levels: (bool, bool)) {
    let mut col = group.next_column().unwrap().unwrap();
    let def = levels.0.then_some(leaf.def.as_slice());
    let rep = levels.1.then_some(leaf.rep.as_slice());
    col.typed::<T>()
        .write_batch(&leaf.values, def, rep)
        .unwrap();
    col.close().unwrap();
}

fn bytes(s: impl AsRef<[u8]>) -> ByteArray {
    ByteArray::from(s.as_ref().to_vec())
}

fn writer<'a>(buf: &'a mut Vec<u8>, schema: &str) -> SerializedFileWriter<&'a mut Vec<u8>> {
    let schema = Arc::new(parse_message_type(schema).unwrap());
    let props = WriterProperties::builder()
        .set_compression(Compression::SNAPPY)
        .build();
    SerializedFileWriter::new(buf, schema, Arc::new(props)).unwrap()
}

/// Row `i` of [`MAIN`] has `id` `i`; the first rows have special values.
fn main_file() -> Vec<u8> {
    let mut buf = Vec::new();
    let mut w = writer(&mut buf, MAIN_SCHEMA);
    let mut start = 0;
    for n in GROUPS {
        let rows = start..start + n;
        start += n;
        let (mut text, mut id, mut score, mut image) =
            (Leaf::new(), Leaf::new(), Leaf::new(), Leaf::new());
        let (mut tags, mut meta_a, mut meta_b) = (Leaf::new(), Leaf::new(), Leaf::new());
        let (mut key, mut value, mut ts, mut big) =
            (Leaf::new(), Leaf::new(), Leaf::new(), Leaf::new());
        for i in rows {
            let n = i as i64;
            match i {
                1 => text.push(None, 0, 0),
                4 => text.push(Some(bytes("x".repeat(2500))), 1, 0),
                _ => text.push(Some(bytes(format!("row {i}"))), 1, 0),
            }
            id.push(Some(n), 0, 0);
            match i {
                0 => score.push(Some(f64::NAN), 1, 0),
                2 => score.push(None, 0, 0),
                _ => score.push(Some(i as f64 * 0.5), 1, 0),
            }
            match i {
                0 => image.push(Some(bytes([PNG, &[0; 100]].concat())), 1, 0),
                3 => image.push(Some(bytes([0xFF, 0xD8, 0xFF, 0xE0, 1, 2])), 1, 0),
                _ => image.push(None, 0, 0),
            }
            let list: Option<Vec<Option<i32>>> = match i {
                0 => Some(vec![Some(1), Some(2)]),
                1 => None,
                2 => Some(vec![]),
                3 => Some(vec![None, Some(5)]),
                _ => Some(vec![Some(i as i32)]),
            };
            match list {
                None => tags.push(None, 0, 0),
                Some(items) if items.is_empty() => tags.push(None, 1, 0),
                Some(items) => {
                    for (j, item) in items.into_iter().enumerate() {
                        let def = if item.is_some() { 3 } else { 2 };
                        tags.push(item, def, i16::from(j > 0));
                    }
                }
            }
            if i == 1 {
                meta_a.push(None, 0, 0);
                meta_b.push(None, 0, 0);
            } else {
                meta_a.push(Some(i as i32), 1, 0);
                match i {
                    2 => meta_b.push(None, 1, 0),
                    _ => meta_b.push(Some(bytes(format!("m{i}"))), 2, 0),
                }
            }
            if i == 0 {
                key.push(Some(bytes("k")), 2, 0);
                value.push(Some(1), 3, 0);
                ts.push(Some(TS_MICROS), 1, 0);
                big.push(Some(i64::MAX), 0, 0);
            } else {
                key.push(None, 0, 0);
                value.push(None, 0, 0);
                ts.push(None, 0, 0);
                big.push(Some(n), 0, 0);
            }
        }
        let mut g = w.next_row_group().unwrap();
        write::<ByteArrayType>(&mut g, &text, (true, false));
        write::<Int64Type>(&mut g, &id, (false, false));
        write::<DoubleType>(&mut g, &score, (true, false));
        write::<ByteArrayType>(&mut g, &image, (true, false));
        write::<Int32Type>(&mut g, &tags, (true, true));
        write::<Int32Type>(&mut g, &meta_a, (true, false));
        write::<ByteArrayType>(&mut g, &meta_b, (true, false));
        write::<ByteArrayType>(&mut g, &key, (true, true));
        write::<Int32Type>(&mut g, &value, (true, true));
        write::<Int64Type>(&mut g, &ts, (true, false));
        write::<Int64Type>(&mut g, &big, (false, false));
        g.close().unwrap();
    }
    w.close().unwrap();
    buf
}

/// Rows so large that their JSON passes the budget of one answer: 15 lists of
/// 101 strings of 2001 characters.
fn wide_file() -> Vec<u8> {
    let schema = "message s {
      optional group items (LIST) { repeated group list { required binary element (STRING); } }
    }";
    let mut buf = Vec::new();
    let mut w = writer(&mut buf, schema);
    let mut items = Leaf::new();
    for row in 0..15 {
        for j in 0..101 {
            let s = char::from(b'a' + (row + j) as u8 % 26).to_string();
            items.push(Some(bytes(s.repeat(2001))), 2, i16::from(j > 0));
        }
    }
    let mut g = w.next_row_group().unwrap();
    write::<ByteArrayType>(&mut g, &items, (true, true));
    g.close().unwrap();
    w.close().unwrap();
    buf
}

/// A file that ends like Parquet, with a footer that is not.
fn bad_file() -> Vec<u8> {
    [
        b"PAR1".as_slice(),
        b"not parquet at all",
        &[0xFF, 0xFF, 0, 0],
        b"PAR1",
    ]
    .concat()
}

/// A schema with groups nested `depth` levels deep, and one row.
fn deep_file(depth: usize) -> Vec<u8> {
    let open = "required group g { ".repeat(depth);
    let close = "} ".repeat(depth);
    let schema = format!("message s {{ {open} required int32 x; {close} }}");
    let mut buf = Vec::new();
    let mut w = writer(&mut buf, &schema);
    let mut g = w.next_row_group().unwrap();
    let mut x = Leaf::new();
    x.push(Some(1), 0, 0);
    write::<Int32Type>(&mut g, &x, (false, false));
    g.close().unwrap();
    w.close().unwrap();
    buf
}

/// Two rows of 1100 string columns of 2001 characters: one row is more than 2 MiB.
fn wide_row_file() -> Vec<u8> {
    let fields: String = (0..1100)
        .map(|i| format!("optional binary c{i} (STRING); "))
        .collect();
    let mut buf = Vec::new();
    let mut w = writer(&mut buf, &format!("message s {{ {fields} }}"));
    let mut g = w.next_row_group().unwrap();
    for i in 0..1100 {
        let mut c = Leaf::new();
        for row in 0..2 {
            let ch = char::from(b'a' + ((i + row) % 26) as u8);
            c.push(Some(bytes(ch.to_string().repeat(2001))), 1, 0);
        }
        write::<ByteArrayType>(&mut g, &c, (true, false));
    }
    g.close().unwrap();
    w.close().unwrap();
    buf
}

/// One row with a list of 6 million nulls: a small file that needs hundreds of MiB
/// to decode.
fn huge_file() -> Vec<u8> {
    let schema = "message s {
      optional group big (LIST) { repeated group list { optional int32 element; } }
    }";
    let n = 6_000_000;
    let mut big = Leaf::new();
    big.def = vec![2; n];
    big.rep = (0..n).map(|i| i16::from(i > 0)).collect();
    let mut buf = Vec::new();
    let mut w = writer(&mut buf, schema);
    let mut g = w.next_row_group().unwrap();
    write::<Int32Type>(&mut g, &big, (true, true));
    g.close().unwrap();
    w.close().unwrap();
    buf
}

/// A dataset job with the test files, done.
async fn done_job(api: &Api) -> String {
    done_job_with(api, Vec::new()).await
}

async fn done_job_with(api: &Api, extra: Vec<FakeFile>) -> String {
    let timeout = api.state.previews.timeout();
    api.state
        .previews
        .set_worker(SERVER, WORKER_MEMORY, timeout);
    api.ready().await;
    let mut files = vec![
        file(MAIN, main_file(), true),
        file(WIDE, wide_file(), true),
        file(BAD, bad_file(), true),
        file(TEXT, b"hello".to_vec(), false),
    ];
    files.extend(extra);
    api.net.set_model(&format!("datasets/{DATASET}"), &files);
    let body = json!({"kind": "dataset", "model_id": DATASET});
    let (status, job) = status_json(api.post("/api/jobs", body).await).await;
    assert_eq!(status, 201, "{job}");
    let id = job["id"].as_str().unwrap().to_owned();
    api.wait_state(&id, "done").await;
    id
}

fn on_disk(api: &Api, path: &str) -> std::path::PathBuf {
    std::path::Path::new(&api.root())
        .join("datasets")
        .join(DATASET)
        .join(path)
}

async fn preview(api: &Api, id: &str, query: &[(&str, &str)]) -> (u16, Value) {
    let query = url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs(query)
        .finish();
    let resp = api
        .client
        .get(api.url(&format!("/api/jobs/{id}/preview?{query}")))
        .header("cookie", &api.cookie)
        .send()
        .await
        .unwrap();
    status_json(resp).await
}

fn ids(page: &Value) -> Vec<i64> {
    let rows = page["rows"].as_array().unwrap();
    rows.iter().map(|r| r[1].as_i64().unwrap()).collect()
}

fn assert_error(answer: &(u16, Value), status: u16, code: &str) {
    let (got, body) = answer;
    assert_eq!(
        (*got, body["error"]["code"].as_str()),
        (status, Some(code)),
        "{body}"
    );
    assert!(
        body["error"]["message"]
            .as_str()
            .is_some_and(|m| !m.is_empty())
    );
}

#[tokio::test]
async fn schema_metadata_and_rows() {
    let api = Api::start().await;
    let id = done_job(&api).await;
    let page = preview(&api, &id, &[("path", MAIN), ("limit", "5")]).await;
    let (status, body) = &page;
    assert_eq!(*status, 200, "{body}");
    println!("{}", serde_json::to_string_pretty(body).unwrap());

    let size = std::fs::metadata(on_disk(&api, MAIN)).unwrap().len();
    assert_eq!(body["path"], MAIN);
    assert_eq!(body["size"], size);
    assert_eq!(body["num_rows"], 256);
    assert_eq!(body["row_groups"], 3);
    assert!(
        body["created_by"]
            .as_str()
            .unwrap()
            .starts_with("parquet-rs")
    );
    assert_eq!(
        (&body["offset"], &body["truncated"]),
        (&json!(0), &json!(false))
    );

    let columns = body["columns"].as_array().unwrap();
    let summary: Vec<Value> = columns
        .iter()
        .map(|c| {
            json!([
                c["name"],
                c["type"],
                c["physical"],
                c["logical"],
                c["nullable"]
            ])
        })
        .collect();
    assert_eq!(
        summary,
        [
            json!(["text", "string", "BYTE_ARRAY", "String", true]),
            json!(["id", "int64", "INT64", null, false]),
            json!(["score", "double", "DOUBLE", null, true]),
            json!(["image", "binary", "BYTE_ARRAY", null, true]),
            json!(["tags", "list<int32>", null, null, true]),
            json!(["meta", "struct<a: int32, b: string>", null, null, true]),
            json!(["attrs", "map<string, int32>", null, null, true]),
            json!(["ts", "timestamp[us, UTC]", "INT64", "Timestamp", true]),
            json!(["big", "int64", "INT64", null, false]),
        ]
    );
    for c in columns {
        assert_eq!(c["compression"], "SNAPPY", "{c}");
        assert!(c["compressed_bytes"].as_u64().unwrap() > 0, "{c}");
        assert!(c["uncompressed_bytes"].as_u64().unwrap() > 0, "{c}");
    }
    // Summed over the three row groups; a group column has none.
    let nulls: Vec<&Value> = columns.iter().map(|c| &c["null_count"]).collect();
    let expected =
        [1, 0, 1, 254, -1, -1, -1, 255, 0].map(|n| if n < 0 { json!(null) } else { json!(n) });
    assert_eq!(nulls, expected.iter().collect::<Vec<_>>());

    let rows = body["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 5);
    let png = json!({"$bytes": PNG.len() + 100, "mime": "image/png"});
    let entry = json!([{"key": "k", "value": 1}]);
    let max = i64::MAX.to_string();
    assert_eq!(
        rows[0],
        json!(["row 0", 0, "NaN", png, [1, 2], {"a": 0, "b": "m0"}, entry, "2023-11-14T22:13:20Z", max])
    );
    assert_eq!(
        rows[1],
        json!([null, 1, 0.5, null, null, null, null, null, 1])
    );
    assert_eq!(
        rows[2],
        json!(["row 2", 2, null, null, [], {"a": 2, "b": null}, null, null, 2])
    );
    let jpeg = json!({"$bytes": 6, "mime": "image/jpeg"});
    assert_eq!(
        rows[3],
        json!(["row 3", 3, 1.5, jpeg, [null, 5], {"a": 3, "b": "m3"}, null, null, 3])
    );
    let cut = json!({"$text": "x".repeat(2000), "length": 2500});
    assert_eq!(rows[4][0], cut);
}

#[tokio::test]
async fn a_moved_dataset_still_has_its_preview() {
    let api = Api::start().await;
    let id = done_job(&api).await;
    let datasets = api.dir.path().join("Datasets");
    std::fs::create_dir(&datasets).unwrap();
    std::fs::write(datasets.join(".hgds-root"), "x").unwrap();
    let resp = api
        .put("/api/settings", json!({"datasets_path": datasets}))
        .await;
    assert_eq!(resp.status(), 200);
    let (status, body) = status_json(api.post("/api/storage/move-datasets", json!({})).await).await;
    assert_eq!((status, &body["moved"]), (200, &json!(1)), "{body}");
    assert!(!on_disk(&api, MAIN).exists());
    assert!(datasets.join(DATASET).join(MAIN).is_file());

    let (status, page) = preview(&api, &id, &[("path", MAIN), ("limit", "2")]).await;
    assert_eq!(status, 200, "{page}");
    assert_eq!(ids(&page), [0, 1]);
}

#[tokio::test]
async fn pages_go_across_row_groups_and_limits_are_clamped() {
    let api = Api::start().await;
    let id = done_job(&api).await;
    let page = |offset: &'static str, limit: &'static str| {
        let api = &api;
        let id = id.clone();
        async move {
            let (status, body) = preview(
                api,
                &id,
                &[("path", MAIN), ("offset", offset), ("limit", limit)],
            )
            .await;
            assert_eq!(status, 200, "{body}");
            body
        }
    };
    // Group 0 into group 1, and group 1 into group 2.
    assert_eq!(ids(&page("2", "3").await), [2, 3, 4]);
    let body = page("5", "3").await;
    assert_eq!((ids(&body), &body["offset"]), (vec![5, 6, 7], &json!(5)));
    // Inside the last group only.
    assert_eq!(
        ids(&page("250", "50").await),
        (250..256).collect::<Vec<_>>()
    );
    // Clamped to 1..=200.
    assert_eq!(ids(&page("0", "0").await), [0]);
    assert_eq!(ids(&page("0", "1000").await), (0..200).collect::<Vec<_>>());
    // Defaults: offset 0, limit 50.
    let (status, body) = preview(&api, &id, &[("path", MAIN)]).await;
    assert_eq!((status, ids(&body)), (200, (0..50).collect::<Vec<_>>()));
    // Past the end: no rows, not an error.
    for offset in ["256", "1000000000000"] {
        let body = page(offset, "10").await;
        assert_eq!(
            (&body["rows"], &body["truncated"]),
            (&json!([]), &json!(false))
        );
    }
    for bad in [
        ("offset", "-1"),
        ("limit", "abc"),
        ("limit", ""),
        ("offset", "1.5"),
    ] {
        let answer = preview(&api, &id, &[("path", MAIN), bad]).await;
        assert_error(&answer, 400, "invalid_request");
    }
}

#[tokio::test]
async fn a_large_page_is_cut_and_the_next_page_goes_on() {
    let api = Api::start().await;
    let id = done_job(&api).await;
    let (status, first) = preview(&api, &id, &[("path", WIDE), ("limit", "200")]).await;
    assert_eq!(status, 200, "{first}");
    let rows = first["rows"].as_array().unwrap();
    assert_eq!(first["truncated"], true);
    assert!((2..15).contains(&rows.len()), "{} rows", rows.len());
    // About 2 MiB: the budget is an estimate a bit above the real size.
    let size = serde_json::to_vec(rows).unwrap().len();
    assert!(size <= 2 * 1024 * 1024, "{size} bytes");
    let cell = &rows[0][0];
    assert_eq!(cell["length"], 101);
    let items = cell["$list"].as_array().unwrap();
    assert_eq!(items.len(), 100);
    assert_eq!(items[0]["length"], 2001);
    assert_eq!(items[0]["$text"].as_str().unwrap().len(), 2000);
    assert_eq!(first["columns"][0]["type"], "list<string>");

    let next = rows.len().to_string();
    let (status, rest) = preview(&api, &id, &[("path", WIDE), ("offset", &next)]).await;
    assert_eq!(status, 200, "{rest}");
    let more = rest["rows"].as_array().unwrap().len();
    assert!(more > 0 && rows.len() + more <= 15, "{more}");
}

#[tokio::test]
async fn files_that_have_no_preview() {
    let api = Api::start().await;
    let id = done_job_with(&api, vec![file(DEEP, deep_file(70), true)]).await;
    let cases = [
        (TEXT, "invalid_request"),
        ("data/other.parquet", "invalid_request"),
        ("../data/train-00000-of-00001.parquet", "invalid_request"),
        ("/etc/x.parquet", "invalid_request"),
        (
            "data/../data/train-00000-of-00001.parquet",
            "invalid_request",
        ),
        ("data//train-00000-of-00001.parquet", "invalid_request"),
        ("data\\train-00000-of-00001.parquet", "invalid_request"),
        ("", "invalid_request"),
    ];
    for (path, code) in cases {
        let answer = preview(&api, &id, &[("path", path)]).await;
        assert_error(&answer, 400, code);
    }
    let answer = preview(&api, &id, &[]).await;
    assert_error(&answer, 400, "invalid_request");
    let answer = preview(&api, "no-such-job", &[("path", MAIN)]).await;
    assert_error(&answer, 404, "not_found");

    let answer = preview(&api, &id, &[("path", BAD)]).await;
    assert_error(&answer, 422, "unreadable_file");
    assert!(
        answer.1["error"]["message"]
            .as_str()
            .unwrap()
            .contains("Parquet")
    );

    let answer = preview(&api, &id, &[("path", DEEP)]).await;
    assert_error(&answer, 422, "unreadable_file");
    assert!(
        answer.1["error"]["message"]
            .as_str()
            .unwrap()
            .contains("nested")
    );

    // A symlink is never followed, even to a file of the same job.
    let link = on_disk(&api, BAD);
    std::fs::remove_file(&link).unwrap();
    std::os::unix::fs::symlink(on_disk(&api, MAIN), &link).unwrap();
    let answer = preview(&api, &id, &[("path", BAD)]).await;
    assert_error(&answer, 400, "invalid_path");

    std::fs::remove_file(on_disk(&api, WIDE)).unwrap();
    let answer = preview(&api, &id, &[("path", WIDE)]).await;
    assert_error(&answer, 404, "not_found");
}

#[tokio::test]
async fn a_hanging_storage_fails_in_time_with_bounded_threads() {
    let api = Api::start().await;
    let id = done_job(&api).await;
    api.faults.hang(FsOp::Read);
    let start = Instant::now();
    let requests = (0..MAX_RUNNING + 2).map(|_| preview(&api, &id, &[("path", MAIN)]));
    let answers = futures_util::future::join_all(requests).await;
    // The limit is 3 x the probe timeout of the test limits (400 ms).
    assert!(
        start.elapsed() < Duration::from_secs(5),
        "{:?}",
        start.elapsed()
    );
    for answer in &answers {
        assert_error(answer, 503, "storage_unavailable");
    }
    // The requests that got no slot never started a thread.
    assert_eq!(api.faults.waiting(), MAX_RUNNING);

    api.faults.release();
    let end = Instant::now() + Duration::from_secs(10);
    loop {
        let (status, body) = preview(&api, &id, &[("path", MAIN), ("limit", "1")]).await;
        if status == 200 {
            assert_eq!(ids(&body), [0]);
            break;
        }
        assert!(Instant::now() < end, "{body}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(api.faults.waiting(), 0);
}

#[tokio::test]
async fn a_row_larger_than_the_budget_comes_alone_and_cut() {
    let api = Api::start().await;
    let id = done_job_with(&api, vec![file(WIDE_ROW, wide_row_file(), true)]).await;
    for offset in ["0", "1"] {
        let (status, page) = preview(&api, &id, &[("path", WIDE_ROW), ("offset", offset)]).await;
        assert_eq!(status, 200, "{page}");
        assert_eq!(page["truncated"], true);
        let rows = page["rows"].as_array().unwrap();
        assert_eq!(rows.len(), 1);
        let cells = rows[0].as_array().unwrap();
        assert_eq!(cells.len(), 1100);
        assert_eq!(cells[0]["length"], 2001);
        assert_eq!(cells[1099], "…");
        let kept = cells.iter().filter(|c| c.is_object()).count();
        assert!((900..1100).contains(&kept), "{kept}");
        let size = serde_json::to_vec(rows).unwrap().len();
        assert!(size <= 2 * 1024 * 1024, "{size} bytes");
    }
}

#[tokio::test]
async fn a_file_that_needs_too_much_memory_fails_and_the_server_goes_on() {
    let api = Api::start().await;
    let id = done_job_with(&api, vec![file(HUGE, huge_file(), true)]).await;
    // A low limit, but enough for a normal file; time enough to reach the limit.
    let memory = 256 << 20;
    api.state
        .previews
        .set_worker(SERVER, memory, Duration::from_secs(60));
    let (status, body) = preview(&api, &id, &[("path", MAIN), ("limit", "3")]).await;
    assert_eq!((status, ids(&body)), (200, vec![0, 1, 2]), "{body}");

    let answer = preview(&api, &id, &[("path", HUGE)]).await;
    assert_error(&answer, 422, "unreadable_file");
    let message = answer.1["error"]["message"].as_str().unwrap();
    assert!(message.contains("too much memory or time"), "{message}");

    // The server lives on.
    assert_eq!(api.job(&id).await["state"], "done");
    let (status, body) = preview(&api, &id, &[("path", MAIN), ("limit", "1")]).await;
    assert_eq!((status, ids(&body)), (200, vec![0]), "{body}");
}

#[tokio::test]
async fn a_slow_parse_times_out_with_its_own_message_and_frees_its_slot() {
    let api = Api::start().await;
    // Written early: a file still open for writing cannot be run.
    let script = api.dir.path().join("slow-worker");
    std::fs::write(&script, "#!/bin/sh\nexec sleep 60\n").unwrap();
    std::fs::set_permissions(&script, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let id = done_job(&api).await;
    let timeout = api.state.previews.timeout();

    api.state
        .previews
        .set_worker(&script, WORKER_MEMORY, Duration::from_millis(500));
    let requests = (0..MAX_RUNNING).map(|_| preview(&api, &id, &[("path", MAIN)]));
    for answer in futures_util::future::join_all(requests).await {
        assert_error(&answer, 422, "unreadable_file");
        let message = answer.1["error"]["message"].as_str().unwrap();
        assert!(message.contains("took too long"), "{message}");
    }

    // The slow workers were killed: all slots are free again.
    api.state
        .previews
        .set_worker(SERVER, WORKER_MEMORY, timeout);
    let requests = (0..MAX_RUNNING).map(|_| preview(&api, &id, &[("path", MAIN), ("limit", "1")]));
    for (status, body) in futures_util::future::join_all(requests).await {
        assert_eq!((status, ids(&body)), (200, vec![0]), "{body}");
    }
}
