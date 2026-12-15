#include "store.h"
#include "circuit.h"
#include <QCryptographicHash>
#include <QDir>
#include <QDirIterator>
#include <QJsonDocument>
#include <QRegularExpression>
#include <QSaveFile>
#include <QStandardPaths>
#ifdef Q_OS_LINUX
#include <QScopeGuard>
#include <fcntl.h>
#include <sys/stat.h>
#endif
#ifdef Q_OS_UNIX
#include <unistd.h>
#endif

void configureUnoTools() {
#ifdef Q_OS_LINUX
    if (!qEnvironmentVariableIsSet("M1A_HOME")) {
        auto root = QStandardPaths::writableLocation(QStandardPaths::GenericDataLocation) + "/SiFlux/Uno";
        if (QFileInfo::exists(root + "/ready"))
            qputenv("M1A_HOME", QFile::encodeName(root));
    }
#endif
}

namespace {
void require(bool condition, const char *message) {
    if (!condition)
        throw QString::fromUtf8(message);
}
void baseName(const QString &name) {
    static const QRegularExpression valid(R"(\A[A-Za-z][A-Za-z0-9_]{0,31}\z)");
    static const QRegularExpression device(R"(\A(CON|PRN|AUX|NUL|COM\d|LPT\d)\z)",
                                           QRegularExpression::CaseInsensitiveOption);
    require(valid.match(name).hasMatch() && !device.match(name).hasMatch(),
            "Use 1–32 letters, digits or underscores, starting with a letter. Avoid reserved device names.");
}
void normal(const QFileInfo &info) {
    require(!info.isSymLink() && !info.isJunction() && !info.isShortcut() && !info.isAlias() &&
                !info.isBundle(),
            "Linked project entries are blocked.");
    if (info.exists()) {
        require(info.canonicalFilePath() == info.absoluteFilePath(), "Project path changed.");
#ifdef Q_OS_UNIX
        require(info.ownerId() == geteuid() &&
                    !(info.permissions() & (QFile::WriteGroup | QFile::WriteOther)),
                "Use owned project entries without shared write access.");
#endif
    }
}
void checkParent(const QString &parent) {
    require(QDir::isAbsolutePath(parent) && QDir::cleanPath(parent) == parent &&
                !parent.contains(QChar::Null),
            "Choose a local project location without traversal.");
    const QFileInfo info(parent);
    normal(info);
    require(info.isDir(), "Project location unavailable.");
}
QByteArray readLocal(const QString &path, int limit) {
    QFileInfo info(path);
    normal(info);
    require(info.isFile(), "Expected a regular sketch file.");
    QFile file(path);
    require(file.open(QIODevice::ReadOnly), "Could not read the sketch.");
    auto data = file.read(limit + 1);
    require(file.error() == QFile::NoError && data.size() <= limit && file.atEnd(),
            "Unreadable or oversized sketch file.");
    return data;
}
void removeOriginal(const QString &dir, const QString &name, const QByteArray &expected) {
    normal(QFileInfo(dir));
    const auto path = dir + "/" + name;
    normal(QFileInfo(path));
    constexpr auto changed = "Original file changed during save. The draft is retained.";
    constexpr auto failed = "Could not remove the original file. The draft is retained.";
#ifdef Q_OS_LINUX
    // Pin the project directory and verify the entry still names the file we read.
    const int parent =
        ::open(QFile::encodeName(dir).constData(), O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC | O_RDONLY);
    require(parent >= 0, changed);
    const auto closeParent = qScopeGuard([parent] { ::close(parent); });
    const auto leaf = QFile::encodeName(name);
    const int fd = ::openat(parent, leaf.constData(), O_NOFOLLOW | O_CLOEXEC | O_NONBLOCK | O_RDONLY);
    require(fd >= 0, changed);
    const auto closeSource = qScopeGuard([fd] { ::close(fd); });
    struct stat source{}, entry{};
    QFile file;
    require(::fstat(fd, &source) == 0 && S_ISREG(source.st_mode) && file.open(fd, QIODevice::ReadOnly) &&
                file.read(expected.size() + 1) == expected && file.error() == QFile::NoError &&
                ::fstatat(parent, leaf.constData(), &entry, AT_SYMLINK_NOFOLLOW) == 0 &&
                entry.st_dev == source.st_dev && entry.st_ino == source.st_ino,
            changed);
    require(::unlinkat(parent, leaf.constData(), 0) == 0, failed);
#else
    require(readLocal(path, 65536) == expected, changed);
    require(QFile::remove(path), failed);
#endif
}
void replace(const QString &path, const QByteArray &data) {
    const QFileInfo info(path);
    normal(info);
    require(!info.exists() || info.isFile(), "Unexpected output type.");
    QSaveFile file(path);
    file.setDirectWriteFallback(false);
    require(file.open(QIODevice::WriteOnly) && file.write(data) == data.size() && file.commit(),
            "Save failed. Check permissions and available space. The draft is retained.");
}
QByteArray encode(const QJsonObject &object) {
    return QJsonDocument(object).toJson(QJsonDocument::Compact);
}
QByteArray revision(const Sketch &sketch) {
    auto files = sketch.files;
    if (!sketch.circuit.isEmpty())
        files.insert("circuit.json", sketch.circuit);
    return QCryptographicHash::hash(encode(files), QCryptographicHash::Sha256).toHex();
}
} // namespace

QString defaultInstructions() {
    return QStringLiteral(R"(# Project instructions

## Workflow
- Inspect the available code and wiring before editing.
- Keep firmware and wiring consistent. Preserve unrelated work.

## Verification
- Request a build after firmware changes. If it fails, diagnose the errors, fix them and request another build.
- Request simulation when it can check the intended behavior.
- Say what passed, what failed and what remains unverified.

## Code and communication
- Use descriptive names and simple code. Prefer non-blocking timing where practical.
- Avoid unnecessary dependencies.
- Explain changes briefly and describe errors in beginner-friendly language.
)");
}

QJsonObject firmwareFiles(QJsonObject files) {
    files.remove(instructionsFile);
    return files;
}

Sketch Sketch::blank(const QString &name) {
    baseName(name);
    return {name,
            {{instructionsFile, defaultInstructions()}, {name + ".ino", R"(void setup() {
}

void loop() {
}
)"}},
            {},
            {}};
}

Sketch Sketch::blink(const QString &name) {
    baseName(name);
    return {name,
            {{instructionsFile, defaultInstructions()},
             {name + ".ino", R"(#include "timing.h"

void setup() {
  pinMode(LED_BUILTIN, OUTPUT);
  Serial.begin(9600);
  Serial.println("Blink ready");
}

void loop() {
  digitalWrite(LED_BUILTIN, HIGH);
  delay(HALF_PERIOD_MS);
  digitalWrite(LED_BUILTIN, LOW);
  delay(HALF_PERIOD_MS);
}
)"},
             {"timing.h", "#pragma once\n\n// Two equal halves make one period.\nconstexpr unsigned "
                          "HALF_PERIOD_MS = 250;\n"}},
            {}};
}

void Sketch::validate() const {
    baseName(name);
    if (!circuit.isEmpty()) {
        auto state = wiring(encode(circuit));
        require(!state.contains("error"), "Invalid or unsupported circuit.");
    }
    require(files.size() <= 8 + int(files.contains(instructionsFile)) && files.contains(main()),
            "Use one matching .ino and up to seven .h or .cpp files.");
    QStringList names;
    for (auto it = files.begin(); it != files.end(); ++it) {
        const auto key = it.key();
        require(key == instructionsFile || key == main() || key.endsWith(".h") || key.endsWith(".cpp"),
                "Unsupported file type.");
        baseName(key.left(key.lastIndexOf('.')));
        require(!names.contains(key, Qt::CaseInsensitive), "Duplicate tab name.");
        names << key;
        const auto text = it.value().toString();
        require(it.value().isString() && !text.contains(QChar::Null) && text.toUtf8().size() <= 65536,
                "Each tab must be UTF-8, up to 64 KiB, without NUL.");
    }
}
QByteArray Sketch::request(bool simulate, int pin) const {
    validate();
    auto tabs = firmwareFiles(files);
    auto source = tabs.take(main());
    QJsonObject request{{"board", board}, {"source", source}, {"tabs", tabs}, {"simulate", simulate}};
    if (pin >= 0)
        request.insert("probe", pin);
    if (simulate && !circuit.isEmpty())
        request.insert("circuit", circuit);
    return encode(request);
}

Book::Book(QString directory) : root(QDir::cleanPath(directory)) {
    require(QDir::isAbsolutePath(root), "Choose an absolute private SIFLUX_HOME.");
    if (!QFileInfo::exists(root)) {
        require(QDir().mkpath(root, QFile::ReadOwner | QFile::WriteOwner | QFile::ExeOwner),
                "Cannot create the private sketchbook.");
    }
    checkRoot();
    normal(QFileInfo(root + "/.lock"));
    lock = std::make_unique<QLockFile>(root + "/.lock");
    lock->setStaleLockTime(std::chrono::milliseconds::zero());
    require(lock->tryLock(), "Sketchbook is busy or locked. Close the other window first.");
}
void Book::checkRoot() const {
    const QFileInfo info(root);
    normal(info);
    require(info.isDir(), "Sketchbook is unavailable.");
#ifdef Q_OS_UNIX
    require(!(info.permissions() & (QFile::ReadGroup | QFile::ReadOther | QFile::ExeGroup | QFile::ExeOther)),
            "Use a private SIFLUX_HOME with mode 0700.");
#endif
}
QStringList Book::list() const {
    checkRoot();
    QStringList names;
    QDirIterator it(root, QDir::AllEntries | QDir::NoDotAndDotDot | QDir::System);
    while (it.hasNext()) {
        it.next();
        if (it.fileName() == ".lock" || it.fileName() == ".draft" || it.fileName() == ".layout")
            continue;
        normal(it.fileInfo());
        baseName(it.fileName());
        require(it.fileInfo().isDir() && names.size() < 64,
                "Use a dedicated sketchbook with up to 64 sketches.");
        names << it.fileName();
    }
    names.sort();
    return names;
}
Sketch Book::openFile(const QString &path) const {
    const QFileInfo file(path);
    const QFileInfo folder(file.path());
    require(file.fileName() == folder.fileName() + ".ino",
            "Select the main .ino file with the same name as its project folder.");
    return open(folder.fileName(), folder.path());
}
void Book::chooseDestination(Sketch &sketch, const QString &path) const {
    const QFileInfo target(path);
    checkParent(target.path());
    require(!QFileInfo::exists(target.path() + "/" + QFileInfo(target.path()).fileName() + ".ino"),
            "Choose a location outside an existing sketch folder.");
    auto name = target.fileName();
    if (name.endsWith(".ino", Qt::CaseInsensitive))
        name.chop(4);
    baseName(name);
    auto text = sketch.files.take(sketch.main());
    sketch.name = name;
    sketch.files.insert(sketch.main(), text);
    sketch.parent = target.path() == root ? QString{} : target.path();
    sketch.revision.clear();
}
Sketch Book::open(const QString &name, const QString &parent) const {
    checkRoot();
    baseName(name);
    Sketch result{name, {}, {}};
    if (!parent.isEmpty() && parent != root) {
        checkParent(parent);
        result.parent = parent;
    }
    const auto dir = directory(result);
    normal(QFileInfo(dir));
    require(QFileInfo(dir).isDir() && QFileInfo(dir).isReadable(), "Sketch directory unavailable.");
    QDirIterator it(dir, QDir::AllEntries | QDir::Hidden | QDir::NoDotAndDotDot | QDir::System);
    while (it.hasNext()) {
        const auto path = it.next();
        if (it.fileName() == "circuit.json") {
            const auto raw = readLocal(path, 65536);
            require(raw.trimmed().startsWith('{'), "Expected a JSON object in circuit.json");
            auto data = wiring(raw);
            require(!data.contains("error"), "Unknown or invalid circuit.json");
            result.circuit = data["graph"].toObject();
            continue;
        }
        require(result.files.size() < 9, "Too many files in sketch.");
        const auto bytes = readLocal(path, 65536);
        require(bytes.isValidUtf8(), "Only UTF-8 source is supported.");
        result.files.insert(it.fileName(), QString::fromUtf8(bytes));
    }
    result.validate();
    result.revision = revision(result);
    return result;
}
void Book::save(Sketch &sketch, const QStringList &removed) const {
    Sketch disk;
    sketch.validate();
    checkRoot();
    if (!sketch.parent.isEmpty())
        checkParent(sketch.parent);
    const auto dir = directory(sketch);
    if (sketch.revision.isEmpty()) {
        require(removed.isEmpty(), "Cannot remove files from a new project.");
        if (parentOf(sketch) == root) {
            const auto names = list();
            require(names.size() < 64 && !names.contains(sketch.name, Qt::CaseInsensitive),
                    "Use a new name or check the 64-sketch limit.");
        }
        require(
            QDir(parentOf(sketch)).mkdir(sketch.name, QFile::ReadOwner | QFile::WriteOwner | QFile::ExeOwner),
            "Cannot create the project folder. Choose a new name or check write permissions.");
    } else {
        disk = open(sketch.name, sketch.parent);
        require(disk.revision == sketch.revision,
                "Files changed on disk. Use Save as to keep both versions.");
    }
    QStringList missing;
    for (const auto &name : disk.files.keys())
        if (!sketch.files.contains(name))
            missing << name;
    require(missing == removed, "Confirm the exact files to remove before saving.");
    for (const auto &name : missing)
        require(!sketch.files.keys().contains(name, Qt::CaseInsensitive),
                "Choose a distinct name before changing filename capitalization.");
    for (auto it = sketch.files.begin(); it != sketch.files.end(); ++it) {
        normal(QFileInfo(dir));
        replace(dir + "/" + it.key(), it.value().toString().toUtf8());
    }
    if (!sketch.circuit.isEmpty()) {
        normal(QFileInfo(dir));
        replace(dir + "/circuit.json", QJsonDocument(sketch.circuit).toJson());
    }
    // Only remove validated original sources after replacement writes succeed.
    for (const auto &name : missing)
        removeOriginal(dir, name, disk.files.value(name).toString().toUtf8());
    sketch.revision = revision(sketch);
    discard();
}
void Book::saveSource(Sketch &document, const QString &name, const QString &text) const {
    auto disk = open(document.name, document.parent);
    require(disk.revision == document.revision, "Files changed on disk. Use Save as to keep both versions.");
    require(disk.files.contains(name), "Save the new tab first.");
    disk.files.insert(name, text);
    disk.validate();
    const auto dir = directory(disk);
    normal(QFileInfo(dir));
    replace(dir + "/" + name, text.toUtf8());
    disk.revision = revision(disk);
    document = disk;
}
void Book::recover(const Sketch &sketch) const {
    sketch.validate();
    checkRoot();
    // Recovery restores content without granting write access to an external path.
    const auto savedRevision = sketch.parent.isEmpty() ? sketch.revision : QByteArray{};
    replace(root + "/.draft", encode({{"version", 1},
                                      {"circuit", sketch.circuit},
                                      {"name", sketch.name},
                                      {"files", sketch.files},
                                      {"revision", QString::fromLatin1(savedRevision)}}));
}
std::optional<Sketch> Book::draft() const {
    checkRoot();
    const auto path = root + "/.draft";
    normal(QFileInfo(path));
    if (!QFileInfo::exists(path))
        return {};
    const auto json = QJsonDocument::fromJson(readLocal(path, 3700000)).object();
    require(json["version"].toInt() == 1,
            "Unknown or corrupt draft. Preserve .draft before moving it aside.");
    Sketch sketch{json["name"].toString(), json["files"].toObject(), json["revision"].toString().toLatin1()};
    if (json.contains("circuit")) {
        require(json["circuit"].isObject(), "Invalid draft circuit.");
        sketch.circuit = json["circuit"].toObject();
    }
    sketch.validate();
    return sketch;
}
void Book::discard() const {
    checkRoot();
    const auto path = root + "/.draft";
    normal(QFileInfo(path));
    require(!QFileInfo::exists(path) || QFile::remove(path), "Cannot remove the old recovery draft.");
}
QByteArray Book::chats() const {
    checkRoot();
    const auto path = root + "/.chats";
    normal(QFileInfo(path));
    return QFileInfo::exists(path) ? readLocal(path, 64000000) : QByteArray{};
}
void Book::saveChats(const QByteArray &data) const {
    checkRoot();
    require(data.size() <= 64000000, "Chat history exceeds 64 MB.");
    replace(root + "/.chats", data);
}
QString Book::preferences() const {
    checkRoot();
    const auto path = root + "/.layout";
    normal(QFileInfo(path));
    require(!QFileInfo::exists(path) || QFileInfo(path).isFile(), "Unexpected layout file.");
    return path;
}
