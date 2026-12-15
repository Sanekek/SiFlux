#pragma once
#include <QComboBox>
#include <QElapsedTimer>
#include <QJsonObject>
#include <QLabel>
#include <QLineEdit>
#include <QPlainTextEdit>
#include <QPushButton>
#include <QTimer>

// Editable value field with non-selectable grey hints painted after the text.
class ValueEdit : public QLineEdit {
    QString suffix, converted;
    void paintEvent(QPaintEvent *) override;

  public:
    explicit ValueEdit(QWidget *parent = nullptr);
    void setHints(const QString &suffix, const QString &converted);
    QString suffixHint() const { return suffix; }
    QString conversionHint() const { return converted; }
};

class Source : public QPlainTextEdit {
    QWidget *gutter;
    QString previous;
    quint64 revision = 0;
    int edits = 0;
    qsizetype churn = 0;

    bool eventFilter(QObject *, QEvent *) override;
    void resizeEvent(QResizeEvent *) override;
    void insertFromMimeData(const QMimeData *) override;

  public:
    explicit Source(const QString &text, bool highlight = true);
    const QString &sourceText() const { return previous; }
    quint64 textRevision() const { return revision; }
    std::function<void(QString)> warning;
    std::function<void()> changed;
};

class Wave : public QWidget {
    QJsonObject data;
    bool focused = false;
    void paintEvent(QPaintEvent *) override;

  public:
    Wave();
    void showTrace(QJsonObject value, bool focus);
    void zoom(bool value) {
        focused = value;
        update();
    }
};

class Monitor : public QWidget {
    QElapsedTimer elapsed;
    QTimer tick;
    QPlainTextEdit *view;
    QPushButton *play, *load;
    QComboBox *baud;
    QLabel *count;
    QByteArray frame, ring;
    bool stress = false, live = false;
    void paintTail();
    void advance();

  public:
    explicit Monitor(QComboBox *port);
    void beginLive();
    void updateLive(qint64 total, QByteArray tail);
    void endLive(bool complete);
    void capture(QByteArray uart);
    void start(bool test);
    void stop();
    bool active() const { return tick.isActive(); }
    qint64 received = 0;
    qsizetype retained() const { return ring.size(); }
};
