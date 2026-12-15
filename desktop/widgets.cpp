#include "widgets.h"
#include <QBoxLayout>
#include <QFontDatabase>
#include <QJsonArray>
#include <QMimeData>
#include <QPainter>
#include <QRegularExpression>
#include <QStyleOptionFrame>
#include <QSyntaxHighlighter>
#include <QTextBlock>
#include <algorithm>

ValueEdit::ValueEdit(QWidget *parent) : QLineEdit(parent) {}
void ValueEdit::setHints(const QString &suffix, const QString &converted) {
    if (this->suffix == suffix && this->converted == converted)
        return;
    this->suffix = suffix;
    this->converted = converted;
    update();
}
void ValueEdit::paintEvent(QPaintEvent *event) {
    QLineEdit::paintEvent(event);
    if (text().isEmpty() || (suffix.isEmpty() && converted.isEmpty()) || !(alignment() & Qt::AlignLeft))
        return;
    QStyleOptionFrame panel;
    initStyleOption(&panel);
    auto area = style()->subElementRect(QStyle::SE_LineEditContents, &panel, this);
    const auto margins = textMargins();
    area.adjust(margins.left(), margins.top(), -margins.right(), -margins.bottom());
    const QFontMetrics metrics(font());
    // Only draw after the whole text. Scrolled or clipped text leaves no room.
    const int start = area.left() + metrics.horizontalAdvance(text()) + 1;
    const int room = area.right() - start + 1;
    if (room <= 0)
        return;
    QString hint = suffix;
    if (!converted.isEmpty())
        hint += (hint.isEmpty() ? "-> " : " -> ") + converted;
    if (metrics.horizontalAdvance(hint) > room)
        hint = metrics.horizontalAdvance(suffix) <= room ? suffix : QString();
    if (hint.isEmpty())
        return;
    QPainter p(this);
    p.setPen(QColor("#8b8e94"));
    p.drawText(QRect(start, area.top(), room, area.height()), Qt::AlignLeft | Qt::AlignVCenter, hint);
}

namespace {
class Highlight final : public QSyntaxHighlighter {
  public:
    explicit Highlight(QTextDocument *doc) : QSyntaxHighlighter(doc) {}
    void highlightBlock(const QString &line) override {
        static const QRegularExpression tokens(
            R"re(//.*|/\*|"(?:[^"\\]|\\.)*"|'(?:[^'\\]|\\.)*'|#\w+|\b\d+\b|\b(?:void|bool|char|int|long|unsigned|float|const|constexpr|if|else|while|for|break|return|static|struct|class|switch|case|true|false|auto)\b|\b[A-Z][A-Z_0-9]+\b|\b\w+(?=\s*\())re");
        bool comment = previousBlockState() == 1;
        int i = 0;
        while (i < line.size()) {
            if (comment) {
                int end = line.indexOf("*/", i);
                setFormat(i, (end < 0 ? line.size() : end + 2) - i, QColor("#98a2ac"));
                if (end < 0)
                    break;
                i = end + 2;
                comment = false;
                continue;
            }
            const auto m = tokens.match(line, i);
            if (!m.hasMatch())
                break;
            i = m.capturedEnd();
            const auto token = m.captured();
            const auto c = token.front();
            if (token == "/*") {
                comment = true;
                setFormat(i - 2, 2, QColor("#98a2ac"));
                continue;
            }
            const bool function = i < line.size() && line[i] == '(';
            QColor color("#c6afe3");
            if (c == '/')
                color = QColor("#98a2ac");
            else if (c == '#')
                color = QColor("#b2bfdf");
            else if (c == '"' || c == '\'')
                color = QColor("#b7d1aa");
            else if (c.isDigit() || c.isUpper())
                color = QColor("#e0bc91");
            else if (function)
                color = QColor("#a7cde7");
            QTextCharFormat format;
            format.setForeground(color);
            if (function && c.isLetter() && !c.isUpper())
                format.setFontWeight(QFont::DemiBold);
            format.setFontItalic(c == '/');
            setFormat(m.capturedStart(), m.capturedLength(), format);
        }
        setCurrentBlockState(comment);
    }
};
QFont fixed() {
    QFont f = QFontDatabase::systemFont(QFontDatabase::FixedFont);
    f.setPointSizeF(11);
    return f;
}
} // namespace

Source::Source(const QString &text, bool highlight) : gutter(new QWidget(this)) {
    setFont(fixed());
    setTabStopDistance(fontMetrics().horizontalAdvance(' ') * 2);
    setAcceptDrops(false);
    setLineWrapMode(NoWrap);
    setViewportMargins(62, 8, 4, 4);
    setPlainText(text);
    previous = toPlainText();
    // QTextDocument::revision also advances during deferred syntax highlighting.
    connect(document(), &QTextDocument::contentsChange, this, [this](int, int removed, int added) {
        if (removed || added)
            ++revision;
    });
    if (highlight)
        new Highlight(document());
    gutter->installEventFilter(this);
    connect(this, &QPlainTextEdit::updateRequest, gutter, [this] { gutter->update(); });
    auto stripe = [this] {
        QTextEdit::ExtraSelection sel;
        sel.cursor = textCursor();
        sel.cursor.clearSelection();
        sel.format.setProperty(QTextFormat::FullWidthSelection, true);
        sel.format.setBackground(QColor("#242629"));
        setExtraSelections({sel});
        gutter->update();
    };
    connect(this, &QPlainTextEdit::cursorPositionChanged, this, stripe);
    stripe();
    connect(this, &QPlainTextEdit::textChanged, this, [this] {
        const auto text = toPlainText();
        if (text == previous)
            return;
        if (text.size() > 65536 || text.toUtf8().size() > 65536 || text.contains(QChar::Null)) {
            const QSignalBlocker block(this);
            setPlainText(previous);
            if (warning)
                warning("Edit rejected · 64 KiB limit or invalid character. Undo history cleared.");
            return;
        }
        churn += std::abs(text.size() - previous.size());
        if (++edits >= 1024 || churn >= 1048576) {
            document()->clearUndoRedoStacks();
            edits = 0;
            churn = 0;
            if (warning)
                warning("Undo history cleared at the local edit limit.");
        }
        previous = text;
        if (changed)
            changed();
    });
}
void Source::insertFromMimeData(const QMimeData *data) {
    if (data->text().size() > 65536) {
        if (warning)
            warning("Paste rejected · 64 KiB per tab.");
        return;
    }
    insertPlainText(data->text());
}
void Source::resizeEvent(QResizeEvent *event) {
    QPlainTextEdit::resizeEvent(event);
    gutter->setGeometry(0, viewport()->y(), 54, viewport()->height());
}
bool Source::eventFilter(QObject *obj, QEvent *event) {
    if (obj != gutter || event->type() != QEvent::Paint)
        return QPlainTextEdit::eventFilter(obj, event);
    QPainter p(gutter);
    for (auto b = firstVisibleBlock(); b.isValid(); b = b.next()) {
        int y = qRound(blockBoundingGeometry(b).translated(contentOffset()).top());
        if (y > height())
            break;
        p.setPen(QColor(b.blockNumber() == textCursor().blockNumber() ? "#ffffff" : "#85898e"));
        p.drawText(0, y, 46, fontMetrics().height(), Qt::AlignRight, QString::number(b.blockNumber() + 1));
    }
    return true;
}

Wave::Wave() {
    setMinimumHeight(140);
    setAccessibleName("Simulated D13 level in virtual seconds");
}
void Wave::showTrace(QJsonObject value, bool focus) {
    data = value;
    focused = focus;
    update();
}
void Wave::paintEvent(QPaintEvent *) {
    QPainter p(this);
    p.fillRect(rect(), QColor("#101113"));
    const auto events = data["events"].toArray();
    if (events.isEmpty())
        return;
    const auto measured = data["measured"].toObject();
    double clock = data["clock_hz"].toDouble();
    double a = measured["rise"].toDouble(), b = measured["next_rise"].toDouble();
    double t0 = events.first().toObject()["cycle"].toDouble();
    double t1 = data["omitted"].toInt() ? events.last().toObject()["cycle"].toDouble()
                                        : data["end_exclusive"].toDouble();
    if (focused && b > a) {
        t0 = std::max(t0, a - (b - a) * 0.15);
        t1 = std::min(t1, b + (b - a) * 0.15);
    }
    if (t1 <= t0 || clock <= 0)
        return;
    const QRectF box(26, 22, width() - 48, height() - 57);
    auto x = [&](double t) { return box.left() + box.width() * (std::clamp(t, t0, t1) - t0) / (t1 - t0); };
    auto y = [&](bool high) { return high ? box.top() : box.bottom(); };
    p.setPen(QPen(QColor("#353639"), 1, Qt::DotLine));
    for (int row = 0; row <= 4; ++row) {
        auto line = box.top() + row * box.height() / 4;
        p.drawLine(QPointF(box.left(), line), QPointF(box.right(), line));
    }
    p.setPen(QColor("#96999e"));
    p.drawText(8, int(y(true)) + 4, "1");
    p.drawText(8, int(y(false)) + 4, "0");
    for (int i = 0; i <= 4; ++i) {
        const auto t = t0 + (t1 - t0) * i / 4;
        p.setPen(QColor("#303236"));
        p.drawLine(QPointF(x(t), 10), QPointF(x(t), box.bottom() + 8));
        p.setPen(QColor("#b3b6bb"));
        p.drawText(QRectF(x(t) - 26, box.bottom() + 10, 52, 22), Qt::AlignCenter,
                   QString::number(t / clock, 'f', focused ? 2 : 1) + "s");
    }
    const auto violation = data["first_violation_cycle"];
    if (b > a) {
        p.fillRect(QRectF(x(a), box.top() - 8, x(b) - x(a), box.height() + 16),
                   QColor(violation.isDouble() && b == violation.toDouble() ? "#413330" : "#30383b"));
    }
    p.setPen(QPen(QColor("#ebeced"), 2));
    for (int i = 0; i < events.size(); ++i) {
        auto e = events[i].toObject();
        double start = e["cycle"].toDouble();
        auto next = i + 1 < events.size() ? events[i + 1].toObject() : QJsonObject();
        double end = next["cycle"].toDouble(t1);
        if (start > t1 || end < t0)
            continue;
        double level = y(e["high"].toBool());
        p.drawLine(QPointF(x(start), level), QPointF(x(end), level));
        if (!next.isEmpty() && end <= t1)
            p.drawLine(QPointF(x(end), level), QPointF(x(end), y(next["high"].toBool())));
    }
    if (violation.isDouble()) {
        p.setPen(QPen(QColor("#e7ac96"), 2, Qt::DashLine));
        p.drawLine(QPointF(x(violation.toDouble()), 6), QPointF(x(violation.toDouble()), box.bottom() + 10));
    }
}

Monitor::Monitor(QComboBox *port) {
    auto column = new QVBoxLayout(this);
    auto bar = new QHBoxLayout;
    column->addLayout(bar);
    baud = new QComboBox;
    baud->setAccessibleName("Replay baud, 8N1");
    baud->addItems({"9600", "19200", "57600", "115200"});
    play = new QPushButton("Play UART");
    load = new QPushButton("1 MB/s test");
    count = new QLabel;
    bar->addWidget(port);
    bar->addWidget(baud);
    bar->addWidget(play);
    bar->addWidget(load);
    bar->addStretch();
    column->addWidget(count);
    view = new QPlainTextEdit;
    view->setReadOnly(true);
    view->setFont(fixed());
    view->setLineWrapMode(QPlainTextEdit::NoWrap);
    view->setPlaceholderText("Virtual UART · no physical port opened");
    column->addWidget(view);
    connect(play, &QPushButton::clicked, this, [this] { start(false); });
    connect(load, &QPushButton::clicked, this, [this] {
        if (active())
            stop();
        else
            start(true);
    });
    connect(&tick, &QTimer::timeout, this, &Monitor::advance);
    capture({});
}
void Monitor::beginLive() {
    capture({});
    live = true;
    baud->setEnabled(false);
    load->setEnabled(false);
    count->setText("Live UART0 · waiting for sketch output");
}
void Monitor::updateLive(qint64 total, QByteArray tail) {
    if (!live || total <= received)
        return;
    received = total;
    ring = std::move(tail);
    paintTail();
}
void Monitor::endLive(bool complete) {
    live = false;
    load->setEnabled(true);
    stop();
    paintTail();
    count->setText((complete ? "Stopped · " : "Incomplete · ") + count->text());
}
void Monitor::capture(QByteArray uart) {
    if (live)
        return;
    frame = std::move(uart);
    stop();
    received = 0;
    ring.clear();
    paintTail();
}
void Monitor::start(bool test) {
    if (live || active())
        return;
    ring.clear();
    received = 0;
    stress = test;
    play->setEnabled(false);
    baud->setEnabled(false);
    load->setText("Stop replay");
    elapsed.start();
    tick.start(33);
}
void Monitor::stop() {
    tick.stop();
    play->setEnabled(!frame.isEmpty());
    baud->setEnabled(true);
    load->setText("1 MB/s test");
}
void Monitor::advance() {
    const qint64 total = stress ? 60000000 : frame.size();
    const auto target =
        std::min(total, elapsed.elapsed() * (stress ? 1000000 : baud->currentText().toInt() / 10) / 1000);
    while (received < target) {
        const auto n = std::min<qint64>(65536, target - received);
        if (stress)
            ring.append(QByteArray(n, 'A'));
        else
            ring.append(frame.mid(received, n));
        received += n;
        if (ring.size() > 65536)
            ring.remove(0, ring.size() - 65536);
    }
    paintTail();
    if (received == total)
        stop();
}
void Monitor::paintTail() {
    count->setText((live ? "Live UART0 · " : "") +
                   QString("%1 B received   ·   %2 B evicted   ·   last 4 KiB")
                       .arg(received)
                       .arg(received - ring.size()));
    view->setPlainText(QString::fromUtf8(ring.right(4096)));
    view->moveCursor(QTextCursor::End);
}
