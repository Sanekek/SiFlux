use super::*;
use crate::{
    libraries::{archive, item},
    tests::Fixture,
};
use std::io::Write;

/// One tar entry with a correct checksum.
pub(crate) fn entry(kind: u8, name: &str, target: &str, mode: &str, data: &[u8]) -> Vec<u8> {
    let mut block = vec![0; BLOCK];
    block[..name.len()].copy_from_slice(name.as_bytes());
    block[100..100 + mode.len()].copy_from_slice(mode.as_bytes());
    block[124..135].copy_from_slice(format!("{:011o}", data.len()).as_bytes());
    block[156] = kind;
    block[157..157 + target.len()].copy_from_slice(target.as_bytes());
    block[257..263].copy_from_slice(b"ustar\0");
    seal(&mut block);
    block.extend(data);
    block.resize(block.len().next_multiple_of(BLOCK), 0);
    block
}

fn seal(block: &mut [u8]) {
    block[148..156].fill(b' ');
    let sum: u32 = block.iter().map(|&b| u32::from(b)).sum();
    block[148..155].copy_from_slice(format!("{sum:06o}\0").as_bytes());
}

pub(crate) fn bzip(entries: &[Vec<u8>]) -> Vec<u8> {
    let mut out = bzip2::write::BzEncoder::new(vec![], bzip2::Compression::fast());
    out.write_all(&entries.concat()).unwrap();
    out.write_all(&[0; 2 * BLOCK]).unwrap();
    out.finish().unwrap()
}

/// Unpacks bytes from a file, as after a download.
fn unpack_bytes(name: &str, bytes: Vec<u8>, to: &Path, unwrap: bool, stop: &AtomicBool) -> Result<()> {
    let folder = Fixture::new();
    let path = folder.path().join("archive");
    fs::write(&path, bytes).unwrap();
    unpack(name, &File::open(path).unwrap(), to, unwrap, stop)
}

fn open(name: &str, bytes: Vec<u8>, to: &Path) -> Result<()> {
    unpack_bytes(name, bytes, to, true, &AtomicBool::default())
}

#[test]
fn files_folders_and_links_arrive() {
    let folder = Fixture::new();
    let long = format!("top/{}/long.h", ["part"; 30].join("/"));
    let mut deep = entry(b'0', "file", "", "644", b"deep");
    deep[345..349].copy_from_slice(b"top/");
    deep[349..353].copy_from_slice(b"a b\0");
    seal(&mut deep[..BLOCK]);
    let tar = [
        entry(b'g', "pax_global_header", "", "666", b"52 comment=0123\n"),
        entry(b'5', "top/", "", "755", b""),
        entry(b'x', "top/bin/PaxHeader/first", "", "644", b"30 mtime=1591054374.017161964\n20 atime=1591054374\n"),
        entry(b'2', "top/bin/first", "second", "777", b""),
        entry(b'1', "top/other", "top/bin/first", "755", b""),
        entry(b'2', "top/bin/second", "real", "777", b""),
        entry(b'0', "top/bin/real", "", "755", &[7; 513]),
        entry(b'5', "top/empty/", "", "755", b""),
        deep,
        entry(b'L', "././@LongLink", "", "0", format!("{long}\0").as_bytes()),
        entry(b'0', "top/cut", "", "644", b"line\r\n"),
        // A link can have both, in any order.
        entry(b'K', "././@LongLink", "", "0", format!("{long}\0").as_bytes()),
        entry(b'L', "././@LongLink", "", "0", format!("{long}.2\0").as_bytes()),
        entry(b'1', "top/cut", "cut", "644", b""),
        entry(b'L', "././@LongLink", "", "0", format!("{long}.3\0").as_bytes()),
        entry(b'K', "././@LongLink", "", "0", b"long.h\0"),
        entry(b'2', "top/cut", "cut", "644", b""),
        entry(b'1', "top/short", "top/bin/real", "755", b""),
        entry(b'2', "top/lib/plug/up", "../../bin/real", "777", b""),
    ];
    open("a.tar.bz2", bzip(&tar), folder.path()).unwrap();
    let read = |name: &str| fs::read(folder.path().join(name)).unwrap();
    for name in ["bin/real", "bin/first", "bin/second", "other", "short", "lib/plug/up"] {
        assert_eq!(read(name), [7; 513], "{name}");
        assert!(!folder.path().join(name).is_symlink());
    }
    assert!(folder.path().join("empty").is_dir());
    assert_eq!(read("a b/file"), b"deep");
    let long = long.strip_prefix("top/").unwrap();
    for end in ["", ".2", ".3"] {
        assert_eq!(read(&format!("{long}{end}")), b"line\r\n", "{end}");
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let mode = |name: &str| fs::metadata(folder.path().join(name)).unwrap().mode() & 0o777;
        assert_eq!((mode("bin/real"), mode("other"), mode("a b/file")), (0o700, 0o700, 0o600));
    }

    let folder = Fixture::new();
    let zip = archive(&[item("top/", ""), item("top/a b/µ.txt", "zip")], "");
    open("a.zip", zip, folder.path()).unwrap();
    assert_eq!(fs::read(folder.path().join("a b/µ.txt")).unwrap(), b"zip");
    // Without a wrapping folder.
    let tool = archive(&[item("tool", "x")], "");
    unpack_bytes("b.zip", tool, folder.path(), false, &AtomicBool::default()).unwrap();
    assert!(folder.path().join("tool").is_file());
}

#[test]
fn unsafe_and_damaged_archives_are_refused() {
    let outside = Fixture::new();
    let folder = outside.path().join("in");
    let refused = |tar: &[Vec<u8>]| {
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir(&folder).unwrap();
        open("a.tar.bz2", bzip(tar), &folder).unwrap_err().to_string()
    };
    for name in ["top/../../x", "/x", "top//x", "top/..", "top/C:x", "top/a\\..\\x", "top/./x"] {
        assert!(refused(&[entry(b'0', name, "", "644", b"x")]).contains("Unsafe path"), "{name}");
        assert!(refused(&[entry(b'5', name, "", "755", b"")]).contains("Unsafe path"), "{name}");
        assert!(open("a.zip", archive(&[item(name, "x")], ""), &folder).is_err(), "{name}");
    }
    let real = entry(b'0', "top/real", "", "644", b"x");
    for target in ["../x", "../top/real", "/etc/passwd", "a/../../../x", "./real"] {
        assert!(refused(&[real.clone(), entry(b'2', "top/link", target, "777", b"")]).contains("Unsafe path"));
        assert!(refused(&[real.clone(), entry(b'1', "top/link", target, "777", b"")]).contains("Unsafe path"));
    }
    assert!(
        refused(&[entry(b'2', "top/a", "b", "777", b""), entry(b'2', "top/b", "a", "777", b"")])
            .contains("missing file")
    );
    assert!(refused(&[real.clone(), real.clone()]).contains("exists"));
    assert!(refused(&[real.clone(), entry(b'1', "top/real", "top/real", "777", b"")]).contains("twice"));
    assert!(refused(&[entry(b'3', "top/device", "", "644", b"")]).contains("not supported"));
    for notes in [
        "12 path=../x\n",
        "30 mtime=1\n",
        "x",
        "1 mtime=1\n",
        "0 mtime=1\n",
        " mtime=1\n",
        "99999999999999999999 mtime=1\n",
    ] {
        let notes = entry(b'x', "top/PaxHeader/real", "", "644", notes.as_bytes());
        assert!(refused(&[notes, real.clone()]).contains("notes are not supported"));
    }
    assert!(refused(&[entry(b'0', "top", "", "644", b"x")]).contains(DAMAGED));
    let mut changed = real.clone();
    changed[0] = b'T';
    assert_eq!(refused(&[changed]), DAMAGED);
    let mut cut = real;
    cut.truncate(BLOCK + 1);
    assert!(open("a.tar.gz", cut.clone(), &folder).is_err());
    assert_eq!(
        untar(cut.as_slice(), &Output { to: &folder.join("cut"), unwrap: true, stop: &AtomicBool::default() })
            .unwrap_err()
            .to_string(),
        DAMAGED
    );
    assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 1, "nothing outside the folder");

    let stop = AtomicBool::new(true);
    let error = unpack_bytes("a.zip", archive(&[item("top/x", "x")], ""), &folder, true, &stop).unwrap_err();
    assert_eq!(error.to_string(), "Stopped");
}
