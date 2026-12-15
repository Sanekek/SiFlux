#pragma once
#include "circuit.h"
#include "store.h"
#include "widgets.h"
#include <QFutureWatcher>
#include <QLineEdit>
#include <QMainWindow>
#include <QSettings>
#include <QStackedWidget>
#include <QTabWidget>
#include <QTreeWidget>

struct Control;
class CodexPanel;
class QSplitter;

class Window : public QMainWindow {
    friend struct Workflow;
    friend struct Benchmark;
    Book book;
    QSettings settings;
    bool chatsReadable = true;
    Sketch document;
    // The working copy includes closed sources. Only open views own undo stacks.
    QJsonObject files;
    QHash<QString, QPair<int, int>> cursors;
    QTreeWidget *tree;
    QPushButton *emptyEditor;
    void rebuildTree();
    void syncTree();
    void openFile(const QString &name);
    void closeTab(int index);
    void showFiles();
    void addFile();
    QStringList selectedFiles() const;
    void fileMenu(QPoint point);
    void openFiles(const QStringList &names);
    void closeFiles(const QStringList &names);
    void renameFile(const QString &name);
    void duplicateFiles(const QStringList &names);
    void deleteFiles(const QStringList &names);
    QTimer recovery, panelTimer;
    bool restarting = false;
    QFutureWatcher<QJsonObject> job;
    Control *control = nullptr;
    bool dirty = false, installing = false, closing = false;
    QByteArray built, measuredInput, serialTail;
    quint64 serialTotal = 0;
    QString serialState;
    bool simulated = false, agentJob = false;
    int samplePin = -1;
    quint64 changeNumber = 0;
    QJsonObject sampled;
    void samplePins();
    void attachWiring();
    QByteArray sampleBuild;
    QTabWidget *tabs, *output, *sidebar;
    QStackedWidget *workspace;
    QSplitter *mainSplit, *contentSplit;
    Circuit *circuit;
    CodexPanel *agent;
    QPushButton *agentToggle;
    QPushButton *switchView, *consoleToggle, *sidebarToggle;
    QLabel *project;
    QLabel *explanation;
    QString blinkHelp;
    QLabel *status, *location, *headline, *detail, *origin;
    QPushButton *build, *run, *cancel, *jump, *focus;
    QComboBox *board, *processor, *port, *selection;
    QLineEdit *find;
    QPlainTextEdit *logs;
    Monitor *monitor;
    Wave *wave;
    QJsonObject last;

    QMenuBar *toolbar();
#ifdef Q_OS_LINUX
    void setupUno();
#endif
    void setupMenus(QMenuBar *menus);
    QWidget *inspector();
    Source *editor() const;
    QString targetName() const;
    QString targetId() const;
    Sketch snapshot() const;
    void install(Sketch project, bool recovered = false);
    void add(const QString &name, const QString &text);
    bool save(bool copy = false);
    bool leave();
    void change(bool create, bool circuit = false);
    void edited();
    void locate();
    void search(bool backward = false);
    void start(bool simulate, int pin = -1, bool requested = false);
    void pollUart();
    void finish();
    void diagnostic();
    void display();
    void remember();
    void closeEvent(QCloseEvent *) override;

  public:
    explicit Window(const QString &directory);
    void offerRecovery();
    ~Window() override;
};
