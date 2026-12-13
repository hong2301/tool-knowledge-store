//! 不依赖外部 API 的核心验证：vec0 KNN、FTS5 中文召回、不可变不变量、配置覆盖。

use anyhow::Result;
use kb::config;
use kb::{init_sqlite_vec, Kernel};
use rusqlite::{params, Connection};
use std::path::Path;

#[test]
fn vec0_knn_works_on_this_platform() -> Result<()> {
    init_sqlite_vec();
    let db = Connection::open_in_memory()?;
    db.execute("CREATE VIRTUAL TABLE v USING vec0(embedding float[4])", [])?;
    db.execute(
        "INSERT INTO v(rowid,embedding) VALUES(1,'[1,0,0,0]'),(2,'[0,1,0,0]')",
        [],
    )?;
    let top: Vec<i64> = {
        let mut st = db.prepare(
            "SELECT rowid FROM v WHERE embedding MATCH ?1 ORDER BY distance LIMIT 2",
        )?;
        let rows = st.query_map(params!["[0.9,0.1,0,0]"], |r| r.get::<_, i64>(0))?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    assert_eq!(top, vec![1, 2]);
    Ok(())
}

#[test]
fn chinese_fts_recall() -> Result<()> {
    init_sqlite_vec();
    let dir = std::env::temp_dir().join(format!("kb-test-fts-{}", kb::db::new_id()));
    let k = Kernel::init(&dir, "base", &[])?;
    k.coll_create("t", "personal", "base", &[])?;
    k.add_text("t", "住宿每晚上限五百元", None)?;
    let r = k.query("t", "住宿上限")?;
    assert_eq!(r["count"], 1, "中文跨字查询应命中：{r}");
    drop(k);
    std::fs::remove_dir_all(dir)?;
    Ok(())
}

#[test]
fn immutable_fields_cannot_be_overridden() -> Result<()> {
    let dir = std::env::temp_dir().join(format!("kb-test-cfg-{}", kb::db::new_id()));
    std::fs::create_dir_all(dir.join("profiles"))?;
    config::write_default_profiles(&dir)?;
    assert!(config::resolve(&dir, "base", &["immutables.schema_version=2".into()]).is_err());
    let c = config::resolve(&dir, "base", &["chunking.child_chars=400".into()])?;
    assert_eq!(c.chunking.child_chars, 400);
    std::fs::remove_dir_all(dir)?;
    Ok(())
}

#[test]
fn data_dir_is_portable() -> Result<()> {
    let a = std::env::temp_dir().join(format!("kb-test-move-a-{}", kb::db::new_id()));
    let b = std::env::temp_dir().join(format!("kb-test-move-b-{}", kb::db::new_id()));
    let k = Kernel::init(&a, "base", &[])?;
    k.coll_create("t", "session", "session", &[])?;
    k.add_text("t", "可移植性测试的正文", None)?;
    drop(k);
    std::fs::rename(&a, &b)?;
    let k2 = Kernel::open(&b, "base", &[])?;
    assert_eq!(k2.query("t", "可移植")?["count"], 1);
    drop(k2);
    std::fs::remove_dir_all(b)?;
    Ok(())
}
