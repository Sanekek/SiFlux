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
    // Programs and links are known in this format too.
    let mut program = item("top/bin/tool", "run");
    program.mode = 0o100755;
    let mut link = item("top/bin/other", "../bin/tool");
    link.mode = 0o120777;
    open("a.zip", archive(&[link, program], ""), folder.path()).unwrap();
    #[cfg(unix)]
    for name in ["bin/tool", "bin/other"] {
        use std::os::unix::fs::MetadataExt;
        let file = folder.path().join(name);
        assert_eq!((fs::read(&file).unwrap(), file.metadata().unwrap().mode() & 0o777), (b"run".into(), 0o700));
    }
    // Without a wrapping folder.
    let tool = archive(&[item("tool", "x")], "");
    unpack_bytes("b.zip", tool, folder.path(), false, &AtomicBool::default()).unwrap();
    assert!(folder.path().join("tool").is_file());
}

/// A note about the next entry, with its own length in front.
fn note(text: &str) -> String {
    let size = text.len() + 2;
    let size = size + (size + 2).to_string().len();
    format!("{size} {text}\n")
}

#[test]
fn notes_and_compressed_forms_of_other_makers_work() {
    let name = format!("top/{}/µ.txt", ["part"; 40].join("/"));
    let notes = |all: &[String]| entry(b'x', "PaxHeader", "", "644", all.concat().as_bytes());
    // GNU writes a size like this once it is big.
    let mut big = entry(b'0', "top/big", "", "644", b"12345");
    big[124..136].copy_from_slice(&[0x80, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 5]);
    seal(&mut big[..BLOCK]);
    // The note has the size, and the entry only a zero.
    let mut sized = entry(b'0', "top/cut", "", "644", b"sized");
    sized[124..135].copy_from_slice(b"00000000000");
    seal(&mut sized[..BLOCK]);
    let tar = [
        notes(&[note(&format!("path={name}")), note("SCHILY.fflags=x"), note("size=5")]),
        sized,
        notes(&[note(&format!("linkpath={name}")), note("mtime=1.5")]),
        entry(b'1', "top/link", "cut", "644", b""),
        big,
        // Notes are only about one entry.
        entry(b'0', "top/last", "", "644", b"last"),
    ]
    .concat();
    let tar = [tar, vec![0; 2 * BLOCK]].concat();
    let mut gz = flate2::write::GzEncoder::new(vec![], flate2::Compression::fast());
    gz.write_all(&tar).unwrap();
    let zst = ruzstd::encoding::compress_to_vec(tar.as_slice(), ruzstd::encoding::CompressionLevel::Fastest);
    for (file, bytes) in [("a.tgz", gz.finish().unwrap()), ("a.tar.zst", zst)] {
        let folder = Fixture::new();
        open(file, bytes, folder.path()).unwrap();
        let read = |name: &str| fs::read(folder.path().join(name)).unwrap();
        assert_eq!(read(name.strip_prefix("top/").unwrap()), b"sized", "{file}");
        assert_eq!((read("link"), read("big"), read("last")), (b"sized".into(), b"12345".into(), b"last".into()));
        assert!(!folder.path().join("cut").exists());
    }
    let folder = Fixture::new();
    let error = open("a.tar.xz", vec![1], folder.path()).unwrap_err().to_string();
    assert!(error.contains("cannot open this kind") && open("a.tar.zst", vec![1], folder.path()).is_err());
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
    for name in ["top/../../x", "/x", "top//x", "top/..", "top/C:x", "top/a\\..\\x"] {
        assert!(refused(&[entry(b'0', name, "", "644", b"x")]).contains("Unsafe path"), "{name}");
        assert!(refused(&[entry(b'5', name, "", "755", b"")]).contains("Unsafe path"), "{name}");
        assert!(open("a.zip", archive(&[item(name, "x")], ""), &folder).is_err(), "{name}");
    }
    let real = entry(b'0', "top/real", "", "644", b"x");
    for target in ["../x", "../top/real", "/etc/passwd", "a/../../../x", "./../../x"] {
        assert!(refused(&[real.clone(), entry(b'2', "top/link", target, "777", b"")]).contains("Unsafe path"));
        assert!(refused(&[real.clone(), entry(b'1', "top/link", target, "777", b"")]).contains("Unsafe path"));
    }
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
    let noted = |text: &str| entry(b'x', "top/PaxHeader/real", "", "644", note(text).as_bytes());
    assert!(refused(&[noted("path=top/../../x"), real.clone()]).contains("Unsafe path"));
    let link = entry(b'2', "top/link", "real", "777", b"");
    assert!(refused(&[real.clone(), noted("linkpath=../../x"), link]).contains("Unsafe path"));
    assert!(refused(&[noted("GNU.sparse.major=1"), real.clone()]).contains("notes are not supported"));
    assert!(refused(&[noted("size=99999"), real.clone()]).contains(DAMAGED));
    let mut link = item("top/link", "../x");
    link.mode = 0o120777;
    assert!(open("a.zip", archive(&[link], ""), &folder).unwrap_err().to_string().contains("Unsafe path"));
    assert!(refused(&[entry(b'0', "top", "", "644", b"x")]).contains(DAMAGED));
    let mut changed = real.clone();
    changed[0] = b'T';
    assert_eq!(refused(&[changed]), DAMAGED);
    let mut cut = real;
    cut.truncate(BLOCK + 1);
    assert!(open("a.tar.gz", cut.clone(), &folder).is_err());
    assert_eq!(
        untar(cut.as_slice(), &Output::new(&folder.join("cut"), true, &AtomicBool::default(), 0))
            .unwrap_err()
            .to_string(),
        DAMAGED
    );
    assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 1, "nothing outside the folder");

    let stop = AtomicBool::new(true);
    let error = unpack_bytes("a.zip", archive(&[item("top/x", "x")], ""), &folder, true, &stop).unwrap_err();
    assert_eq!(error.to_string(), "Stopped");
}

#[test]
fn the_ways_of_other_makers_to_pack_things_work() {
    let link = |name: &str, target: &str| entry(b'2', name, target, "777", b"");
    let tar = bzip(&[
        entry(b'5', "./", "", "755", b""),
        entry(b'5', "./top/", "", "755", b""),
        // A folder with a link in it, under two names.
        link("./top/current", "./versions/new"),
        link("./top/versions/new", "2"),
        entry(b'0', "./top/versions/2/bin/tool", "", "755", b"run"),
        link("./top/versions/2/tool", "./bin/tool"),
        link("top/through", "current/bin/./tool"),
        // Neither of these can be copied, and nothing needs them.
        link("top/versions/2/self", ".."),
        link("top/gone", "nowhere"),
        link("top/a", "b"),
        link("top/b", "a"),
        link("top/all", "."),
    ]);
    let folder = Fixture::new();
    open("A.TAR.BZ2", tar, folder.path()).unwrap();
    let is = |name: &str| fs::read(folder.path().join(name)).is_ok_and(|bytes| bytes == b"run");
    for name in ["versions/2", "versions/new", "current"] {
        assert!(is(&format!("{name}/tool")) && is(&format!("{name}/bin/tool")), "{name}");
    }
    assert!(is("through"));
    for name in ["gone", "a", "b", "all", "current/self"] {
        assert!(!folder.path().join(name).exists(), "{name}");
    }
}

#[test]
fn an_archive_cannot_fill_the_disk() {
    let folder = Fixture::new();
    let stop = AtomicBool::default();
    let output = |room: u64| {
        let output = Output::new(folder.path(), false, &stop, 0);
        output.room.set(room);
        output
    };
    let refused = |result: Result<()>| {
        let error = result.unwrap_err().to_string();
        assert!(error.contains("far more than its size"), "{error}");
    };
    let tar = |entries: &[Vec<u8>]| [entries.concat(), vec![0; 2 * BLOCK]].concat();
    let big = tar(&[entry(b'0', "a", "", "644", &[0; 9000])]);
    refused(untar(big.as_slice(), &output(LEAST + 8999)));
    fs::remove_file(folder.path().join("a")).unwrap();
    untar(big.as_slice(), &output(LEAST + 9000)).unwrap();
    // Files without anything in them count, and so does what goes with other entries.
    let many: Vec<_> = (0..9).map(|n| entry(b'5', &format!("d{n}"), "", "755", b"")).collect();
    refused(untar(tar(&many).as_slice(), &output(LEAST * 8)));
    refused(untar(tar(&[entry(b'5', "e", "", "755", &[0; 9000])]).as_slice(), &output(LEAST + 8999)));
    // A link becomes a copy.
    let twice = tar(&[entry(b'0', "f", "", "644", &[0; 9000]), entry(b'2', "g", "f", "777", b"")]);
    refused(untar(twice.as_slice(), &output(2 * LEAST + 17_999)));
    // Links to folders with links to folders double what there is.
    let mut links = vec![entry(b'0', "l0/a", "", "644", b"x")];
    for n in 1..30 {
        let below = format!("../l{}", n - 1);
        links.extend(["a", "b"].map(|name| entry(b'2', &format!("l{n}/{name}"), &below, "777", b"")));
    }
    refused(untar(tar(&links).as_slice(), &output(LEAST * 200)));

    let zip = folder.path().join("a.zip");
    fs::write(&zip, archive(&[item("z", [0; 9000])], "")).unwrap();
    let zip = File::open(zip).unwrap();
    refused(unzip(&zip, &output(LEAST + 8999)));
    assert!(fs::metadata(folder.path().join("z")).unwrap().len() < 9000);
}
