#pragma once
#include <QDateTime>
#include <QJsonObject>
#include <QPointer>
#include <QProcess>
#include <QTemporaryDir>
#include <QTimer>
#include <QWidget>
#include <functional>
#include <memory>
#include <optional>

class QSettings;
class QListWidget;
class QLineEdit;
class Source;
class Circuit;
class QPlainTextEdit;
class QTextEdit;
class QLabel;
class QComboBox;
class QCheckBox;
class QProgressBar;
class QTabWidget;
class QPushButton;

/// Compact labeled horizontal bar showing remaining account quota from green to red.
class LimitBar final : public QWidget {
    QString shortLabel, longName, unavailableNote;
    bool available = false;
    int usedPercent = 0;
    qint64 resetsAt = 0;
    QString windowLabel;
    QDateTime updatedAt;
    bool clickable = false, refreshing = false;

    QFont labelFont() const;
    void paintEvent(QPaintEvent *) override;
    void enterEvent(QEnterEvent *) override { update(); }
    void leaveEvent(QEvent *) override { update(); }
    void mouseReleaseEvent(QMouseEvent *) override;
    bool event(QEvent *) override;

  public:
    std::function<void()> onClick;
    LimitBar(QString label, QString name, QWidget *parent = nullptr);
    void setLimit(bool hasLimit, int used, qint64 reset, const QString &window, const QDateTime &updated);
    void setInteraction(bool canClick, bool isRefreshing, const QString &unavailable = {});
    void refreshTooltip();
    bool isAvailable() const { return available; }
    int leftPercent() const { return available ? qBound(0, 100 - usedPercent, 100) : 0; }
    QColor fillColor() const;
    QSize sizeHint() const override;
    QSize minimumSizeHint() const override;
};

class CodexPanel : public QWidget {
    friend struct Workflow;
    QTextEdit *history;
    QPlainTextEdit *input;
    enum class Author { User, Codex, SiFlux };
    struct Message {
        Author author;
        QString text;
        QString model, effort;
    };
    QList<Message> messages;
    QString pending;
    qsizetype transcriptBytes = 0;
    QString contextLabel(qsizetype bytes) const;
    void renderMessages();
    QByteArray promptHistory() const;
    struct Session {
        QList<Message> messages;
        QString draft, lastUsage;
        int requests;
        qint64 tokens;
    };
    QList<Session> sessions;
    Session activeSession() const;
    void prependSession(const Session &session);
    QListWidget *recent;
    QLineEdit *search;
    QLabel *hint, *title;
    bool eventFilter(QObject *, QEvent *) override;
    void switchSession(int row = -1);
    struct Attachment {
        QPointer<Source> source;
        QString name, original;
        quint64 revision;
        int start, length;
    };
    QList<Attachment> attached;
    QString replacement;
    int target = -1;
    QLabel *state, *context;
    QPushButton *send, *clear, *withCode, *review;
    QCheckBox *includeFile, *includeCircuit, *includeSketch;
    QPushButton *inspect;
    QPlainTextEdit *sharedData;
    int sketchIndex() const;
    QByteArray circuitData(int index) const;
    QByteArray circuitPrompt(const QByteArray &chat, const QByteArray &data, bool sketch) const;
    QPlainTextEdit *proposalDiff() const;
    void decideProposal(bool accept);
    Circuit *circuit = nullptr;
    bool circuitTurn = false, freePlacement = false;
    std::optional<quint64> sharedRevision;
    QJsonObject proposedDesign;
    QString wiringDiff;
    bool hasProposal() const { return target >= 0 || !proposedDesign.isEmpty() || !fileEdits.isEmpty(); }
    QComboBox *mode;
    QPushButton *nextStep, *dismiss;
    bool projectTurn = false, running = false, newWiring = false;
    QJsonObject scope, fileEdits, originals;
    QByteArray projectBase;
    QString action;
    int contact = 0, attempts = 0;
    QPushButton *instructionsButton;
    int instructionsAccess = 0;
    int sourceAccess = 2, wiringAccess = 2, toolAccess = 2;
    QList<QPair<QString, QString>> results;
    void projectRequest(bool continuation);
    void receiveProject();
    void clearTask();
    void advanceTask();
    bool waiting() const { return !action.isEmpty() || !results.isEmpty(); }
    bool projectCurrent() const;
    void projectApplied();
    QByteArray projectSchema() const;
    static QByteArray projectInstructions(bool wiring);
    static bool sensitive(const QByteArray &data);
    static constexpr int requestLimitBytes = 8000000;
    static QString sourceDiff(const QString &name, const QString &original, const QString &next);
    static bool validText(const QString &text);
    bool sharingWiring() const;
    bool wiringView = false, inlineEdit = false;
    QComboBox *model, *effort;
    QProgressBar *meter;
    QAction *refreshQuota;
    LimitBar *limit5h, *limit7d;
    struct LimitState {
        bool available = false;
        int usedPercent = 0;
        qint64 resetsAt = 0;
        QString windowLabel;
    };
    LimitState fiveHourLimit, weeklyLimit;
    QDateTime quotaUpdatedAt;
    int requests = 0;
    qint64 tokens = 0;
    QString quota, lastUsage, cliVersion;
    bool writing = false;
    QByteArray writeRevision;
    bool readingLimits = false, initialized = false, autoEdit = false;
    QByteArray events;
    int received = 0;
    QTabWidget *tabs;
    QProcess client;
    QTimer deadline;
    std::unique_ptr<QTemporaryDir> directory;
    QByteArray reply, prompt;
    QString requestModel, requestEffort;
    QString failure;
    bool checking = false;
    qint64 group = 0;

    void launch(bool account);
    void readLimits();
    void readTurn();
    QByteArray instructions(bool shareCode) const;
    void applyProposal();
    void submit(bool shareCode = false, bool direct = false);
    QByteArray reviewCode(const QByteArray &chat);
    bool current() const;
    void receiveProposal();
    void receiveCircuit();
    void checkReplacement();
    void reviewProposal();
    void discardProposal(const QString &reason);
    void drain();
    void stop(const QString &reason);
    void finished(int code, QProcess::ExitStatus exit);
    QByteArray composerPrompt(const QByteArray &chat, Source *source) const;
    Source *activeSource() const;

    bool structuredReply() const { return writing || inlineEdit || circuitTurn || projectTurn; }
    void refresh();

  public:
    std::function<void()> openInstructions;
    void setInstructionsEnabled(bool enabled);
    void refreshSource();
    explicit CodexPanel(QTabWidget *sources = nullptr);
    ~CodexPanel() override;
    using Evidence = QList<QPair<QString, QString>>;
    std::function<Evidence()> evidence;
    std::function<QJsonObject()> projectFiles;
    std::function<Source *(const QString &)> editFile;
    std::function<void()> showWiring, cancelTool;
    std::function<Circuit *()> prepareCanvas;
    std::function<void(bool)> finishNewCircuit;
    std::function<QString(const QString &, int)> runTool;
    void completed(Evidence data, const QString &outcome);
    std::function<QByteArray()> projectRevision;
    std::function<QString(const QString &, const QString &)> saveSource;
    void setCircuit(Circuit *editor);
    std::function<bool()> canEditCircuit;
    void setContext(const QString &board, bool wiring);
    void reset(bool archive = false);
    void savePreferences(QSettings &settings) const;
    void restorePreferences(const QSettings &settings);
    QByteArray saveChats() const;
    void restoreChats(const QByteArray &data);
};
