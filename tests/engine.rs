//! End-to-end exercise of the admin-free paths, driving the library directly: folder backup,
//! zip backup + verify + restore, exclusions, the AutoBackup.ini importer, and the product-key
//! decoder.

use std::fs;
use std::path::{Path, PathBuf};

use safeharbor::config::{DestKind, Job, OnConflict};
use safeharbor::engine::{self, restore, verify};
use safeharbor::items::productkeys;
use safeharbor::logging::{NullSink, RunLog};

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("sh_{name}_{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

fn write(p: &Path, s: &str) {
    if let Some(parent) = p.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(p, s).unwrap();
}

fn make_tree(root: &Path) {
    write(&root.join("a.txt"), "alpha");
    write(&root.join("sub/b.txt"), "bravo");
    write(&root.join("sub/skip.tmp"), "junk");
    write(&root.join("deep/c/d.txt"), "delta");
}

fn log() -> RunLog {
    RunLog::start("test", Box::new(NullSink)).unwrap()
}

fn no_progress() -> impl FnMut(&Path, u64, u64, u64, u64) {
    |_, _, _, _, _| {}
}

#[test]
fn folder_backup_copies_tree_and_honours_exclusions() {
    let src = tmp("fb_src");
    make_tree(&src);
    let dest = tmp("fb_dest");

    let mut job = Job::new("fb", &dest);
    job.sources = vec![src.clone()];
    job.dest_kind = DestKind::Folder;
    job.dated_subfolder = false;
    job.exclusions = vec!["*.tmp".into()];

    let l = log();
    let stats = engine::run_backup(&job, &l, &mut no_progress()).unwrap();
    assert_eq!(stats.files_failed, 0);
    assert_eq!(stats.files_copied, 3, "a.txt, b.txt, d.txt — skip.tmp excluded");

    let root = dest.join(src.file_name().unwrap());
    assert!(root.join("a.txt").exists());
    assert!(root.join("sub/b.txt").exists());
    assert!(!root.join("sub/skip.tmp").exists(), "excluded file must not be copied");
    assert!(root.join("deep/c/d.txt").exists());
}

#[test]
fn zip_backup_verify_and_restore_roundtrip() {
    let src = tmp("zip_src");
    make_tree(&src);
    let dest = tmp("zip_dest");

    let mut job = Job::new("zip", &dest);
    job.sources = vec![src.clone()];
    job.dest_kind = DestKind::Zip;
    job.dated_subfolder = false;

    let l = log();
    engine::run_backup(&job, &l, &mut no_progress()).unwrap();
    let zip = dest.join("zip.zip");
    assert!(zip.exists(), "zip produced");

    // Verify: all good against the manifest.
    let rep = verify::verify_zip(&zip, &l).unwrap();
    assert!(!rep.missing_manifest);
    assert_eq!(rep.checked, rep.ok);
    assert!(rep.mismatched.is_empty());
    assert_eq!(rep.checked, 4, "all four files including skip.tmp (no exclusions here)");

    // Restore into a fresh folder and compare contents.
    let into = tmp("zip_restore");
    let n = restore::restore_zip(&zip, &into, OnConflict::Overwrite, &l).unwrap();
    assert_eq!(n, 4);
    let base = src.file_name().unwrap();
    assert_eq!(
        fs::read_to_string(into.join(base).join("a.txt")).unwrap(),
        "alpha"
    );
    assert_eq!(
        fs::read_to_string(into.join(base).join("deep/c/d.txt")).unwrap(),
        "delta"
    );
}

#[test]
fn ini_import_substitutes_drive_and_strips_recurse_flag() {
    let dir = tmp("ini");
    let ini = dir.join("MyJob.ini");
    write(
        &ini,
        "[FILES]\nFilesCount=1\nFile1=!:\\docs\\note.txt\n\
         [DIRS]\nDirsCount=2\nDir1=!:\\Users\\Me\\Sync/S\nDir2=!:\\flat\n\
         [CONFIG]\nAlwaysOverWrite=1\nVSSEnabled=1\n",
    );
    let job = safeharbor::iniimport::import(&ini, Path::new("E:\\Backups"), Some("D")).unwrap();
    assert_eq!(job.name, "MyJob");
    assert_eq!(job.on_conflict, OnConflict::Overwrite);
    assert!(job.use_vss);
    assert!(job.sources.contains(&PathBuf::from("D:\\docs\\note.txt")));
    assert!(job.sources.contains(&PathBuf::from("D:\\Users\\Me\\Sync")), "/S stripped");
    assert!(job.sources.contains(&PathBuf::from("D:\\flat")));
}

#[test]
fn conflict_keep_both_makes_unique_names() {
    let src = tmp("cb_src");
    write(&src.join("x.txt"), "one");
    let dest = tmp("cb_dest");

    let mut job = Job::new("cb", &dest);
    job.sources = vec![src.clone()];
    job.dest_kind = DestKind::Folder;
    job.dated_subfolder = false;
    job.on_conflict = OnConflict::KeepBoth;

    let l = log();
    engine::run_backup(&job, &l, &mut no_progress()).unwrap();
    // second run with changed content should keep both
    write(&src.join("x.txt"), "two");
    engine::run_backup(&job, &l, &mut no_progress()).unwrap();

    let root = dest.join(src.file_name().unwrap());
    assert!(root.join("x.txt").exists());
    assert!(root.join("x (1).txt").exists(), "keep-both produced a second copy");
}

#[test]
fn product_key_decode_shape() {
    let blob = vec![0u8; 164];
    let key = productkeys::decode_product_key(&blob).expect("decodes");
    assert_eq!(key.len(), 29);
    assert_eq!(key.matches('-').count(), 4);
    assert!(productkeys::decode_product_key(&[0u8; 10]).is_none());
}
