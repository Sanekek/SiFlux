#pragma once
#include <QJsonObject>
#include <QLockFile>
#include <memory>
#include <optional>

void configureUnoTools();
inline constexpr auto instructionsFile = "AGENTS.md";
QString defaultInstructions();
QJsonObject firmwareFiles(QJsonObject files);

// Only the local chooser supplies an external parent. Never accept a project-supplied path,
// recipe or IDE setting. A draft covers all project files, including closed ones.
struct Sketch {
    QString name;
    QJsonObject files;
    QByteArray revision;
    QJsonObject circuit{};
    QString parent{};     // Empty uses the private sketchbook. Never serialized.
    QString board{"uno"}; // Session selection only. Never read from project files.
    QString main() const { return name + ".ino"; }
    static Sketch blank(const QString &name);
    static Sketch blink(const QString &name);
    void validate() const;
    QByteArray request(bool simulate, int pin = -1) const;
};

class Book {
    QString root;
    std::unique_ptr<QLockFile> lock;
    void checkRoot() const;

  public:
    explicit Book(QString directory);
    QStringList list() const;
    Sketch open(const QString &name, const QString &parent = {}) const;
    Sketch openFile(const QString &path) const;
    void chooseDestination(Sketch &sketch, const QString &path) const;
    QString parentOf(const Sketch &sketch) const { return sketch.parent.isEmpty() ? root : sketch.parent; }
    QString directory(const Sketch &sketch) const { return parentOf(sketch) + "/" + sketch.name; }
    void save(Sketch &sketch, const QStringList &removed = {}) const;
    void saveSource(Sketch &document, const QString &name, const QString &text) const;
    void recover(const Sketch &sketch) const;
    std::optional<Sketch> draft() const;
    void discard() const;
    QString path() const { return root; }
    QByteArray chats() const;
    void saveChats(const QByteArray &data) const;
    QString preferences() const;
};
