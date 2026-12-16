#include "circuit.h"
#include "widgets.h"
#include <QApplication>
#include <QBoxLayout>
#include <QButtonGroup>
#include <QJsonArray>
#include <QJsonDocument>
#include <QKeyEvent>
#include <QMouseEvent>
#include <QPainter>
#include <QPlainTextEdit>
#include <QRegularExpression>
#include <QSet>
#include <QShortcut>
#include <QSignalBlocker>
#include <QTextEdit>
#include <algorithm>
#include <cmath>
#include <utility>

namespace {
const QString instructions =
    "Click two pins to add or remove a wire. Drag to select · Ctrl/Shift-click to "
    "toggle · Middle-drag or Space + left-drag to pan · Scroll to zoom. Double-click a part label to "
    "edit its value or name.";
QPointF point(const QJsonValue &value) {
    auto v = value.toArray();
    return {v[0].toDouble(), v[1].toDouble()};
}
QColor ledTint(const QString &color) {
    if (color == "green")
        return QColor("#92c9a6");
    if (color == "blue")
        return QColor("#8dbceb");
    if (color == "amber")
        return QColor("#f1bf76");
    if (color == "white")
        return QColor("#f4f5f7");
    return QColor("#eb9388");
}

struct Quantity {
    QString key, label;
    QStringList units, presets;
};
Quantity quantity(const QString &kind) {
    if (kind == "Capacitor")
        return {"picofarads",
                "Capacitance",
                {"pF", "nF", "µF", "mF"},
                {"22 pF", "10 nF", "100 nF", "1 µF", "10 µF", "100 µF"}};
    if (kind == "Inductor")
        return {"nanohenries",
                "Inductance",
                {"nH", "µH", "mH", "H"},
                {"1 µH", "10 µH", "100 µH", "1 mH", "10 mH"}};
    if (kind == "Resistor" || kind == "Potentiometer" || kind == "Photoresistor")
        return {"ohms",
                "Resistance",
                {"Ω", "kΩ", "MΩ", "GΩ"},
                {"100 Ω", "220 Ω", "330 Ω", "470 Ω", "1 kΩ", "4.7 kΩ", "10 kΩ", "100 kΩ", "1 MΩ"}};
    if (kind == "Battery")
        return {"millivolts", "Voltage", {"mV", "V"}, {"1.5 V", "3.3 V", "5 V", "9 V", "12 V"}};
    if (kind == "Fuse")
        return {"milliamps", "Current rating", {"mA", "A"}, {"100 mA", "250 mA", "500 mA", "1 A", "2 A"}};
    return {};
}

int scaledUnit(int number, const Quantity &q) {
    int scale = 1, index = 0;
    while (number / scale >= 1000 && index + 1 < q.units.size()) {
        scale *= 1000;
        ++index;
    }
    return index;
}

QString formattedNumber(int number, const Quantity &q) {
    if (!number)
        return {};
    const int index = scaledUnit(number, q);
    int scale = 1;
    for (int i = 0; i < index; ++i)
        scale *= 1000;
    return QString::number(double(number) / scale, 'g', 10) + " " + q.units[index];
}

QString formatted(const QJsonObject &component) {
    const auto kind = component["kind"].toString();
    auto value = component["value"].toObject();
    if (kind == "LED") {
        auto color = value["color"].toString();
        return color.left(1).toUpper() + color.mid(1);
    }
    const auto q = quantity(kind);
    return formattedNumber(value[q.key].toInt(), q);
}

struct TypedValue {
    int number = 0, unit = 0;
    bool unitGiven = false;
};

TypedValue parseQuantity(QString text, const Quantity &q) {
    text = text.trimmed().replace("μ", "µ").replace("u", "µ");
    static const QRegularExpression pattern(R"(^([0-9]+(?:\.[0-9]+)?|\.[0-9]+)\s*([^\s]*)$)");
    const auto match = pattern.match(text);
    if (!match.hasMatch())
        return {};
    auto unit = match.captured(2);
    if (q.key == "ohms") {
        if (unit == "K" || unit == "KΩ")
            unit = "kΩ";
        if (unit == "k" || unit == "M" || unit == "G")
            unit += "Ω";
    }
    const int index = unit.isEmpty() ? 0 : q.units.indexOf(unit);
    if (index < 0)
        return {};
    // Shift the decimal point exactly. Reject sub-unit values instead of rounding.
    auto digits = match.captured(1);
    const auto dot = digits.indexOf('.');
    int places = dot < 0 ? 0 : digits.size() - dot - 1;
    digits.remove('.');
    while (places > index * 3 && digits.endsWith('0')) {
        digits.chop(1);
        --places;
    }
    if (places > index * 3)
        return {};
    digits += QString(index * 3 - places, '0');
    bool ok;
    const int number = digits.toInt(&ok);
    if (!ok || number < 1 || number > 1000000000)
        return {};
    return {number, index, !match.captured(2).isEmpty()};
}

int parseValue(QString text, const Quantity &q) {
    return parseQuantity(text, q).number;
}

// Map free-form panel or label text to the stored property. The backend
// validates the same ranges, so only accepted quantities reach the graph.
std::optional<QJsonObject> componentProperty(const QString &kind, const QString &text) {
    if (kind == "LED") {
        static const QStringList colors{"red", "green", "blue", "amber", "white"};
        const auto color = text.trimmed().toLower();
        if (!colors.contains(color))
            return std::nullopt;
        return QJsonObject{{"color", color}};
    }
    const auto q = quantity(kind);
    const int number = q.key.isEmpty() ? 0 : parseValue(text, q);
    if (!number)
        return std::nullopt;
    return QJsonObject{{q.key, number}};
}

QString invalidValue(const QString &kind, const Quantity &q) {
    if (kind == "LED")
        return "Choose Red, Green, Blue, Amber or White.";
    if (q.key.isEmpty())
        return "This part has no editable value.";
    return "Use 1–1,000,000,000 whole " + q.units.first() + " or an equivalent value such as " +
           q.presets[2] + ".";
}

std::pair<QString, QString> valueHints(const Quantity &q, const QString &text) {
    const auto typed = parseQuantity(text, q);
    if (!typed.number)
        return {};
    // A missing unit is shown in grey after the digits. Any other zone shows
    // the same quantity rewritten with a different, more readable prefix.
    const QString suffix = typed.unitGiven ? QString() : " " + q.units.first();
    const QString converted =
        scaledUnit(typed.number, q) != typed.unit ? formattedNumber(typed.number, q) : QString();
    return {suffix, converted};
}

QString designator(const QString &kind) {
    static const QMap<QString, QString> prefixes{
        {"Resistor", "R"}, {"Capacitor", "C"},      {"Inductor", "L"},    {"Diode", "D"},
        {"LED", "D"},      {"Potentiometer", "RV"}, {"Pushbutton", "SW"}, {"Switch", "SW"},
        {"Buzzer", "BZ"},  {"Battery", "BT"},       {"Fuse", "F"},        {"Photoresistor", "PR"},
        {"Ground", "GND"}, {"Junction", "J"},
    };
    return prefixes.value(kind, "P");
}

QString freshId(const QJsonObject &parts, const QString &kind) {
    const auto prefix = designator(kind);
    int number = 1;
    while (parts.contains(prefix + QString::number(number)))
        ++number;
    return prefix + QString::number(number);
}

// Keep placement inside the editor. The list retains the mouse grab until
// release, including while the pointer is over the schematic.
class Palette final : public QListWidget {
    QPoint start;
    bool armed = false, moving = false;
    int angle = 0;
    QPointF cursorAt;
    void keyPressEvent(QKeyEvent *e) override {
        if (armed && currentItem() && e->key() == Qt::Key_R && !e->modifiers()) {
            if (currentItem()->text() != "Junction")
                angle = (angle + 90) % 360;
            if (moving)
                board->preview(currentItem()->text(), cursorAt, angle);
            return;
        }
        QListWidget::keyPressEvent(e);
    }
    Board *board;
    void mousePressEvent(QMouseEvent *e) override {
        start = e->pos();
        armed = e->button() == Qt::LeftButton && itemAt(start);
        QListWidget::mousePressEvent(e);
    }
    void mouseMoveEvent(QMouseEvent *e) override {
        if (!currentItem() || !armed || !e->buttons().testFlag(Qt::LeftButton))
            return QListWidget::mouseMoveEvent(e);
        if (!moving && (e->pos() - start).manhattanLength() < QApplication::startDragDistance())
            return;
        moving = true;
        viewport()->setCursor(Qt::ClosedHandCursor);
        cursorAt = board->mapFromGlobal(e->globalPosition());
        board->preview(currentItem()->text(), cursorAt, angle);
    }
    void mouseReleaseEvent(QMouseEvent *e) override {
        const bool drop = moving && e->button() == Qt::LeftButton;
        const auto pos = board->mapFromGlobal(e->globalPosition());
        const int rotation = angle;
        cancel();
        QListWidget::mouseReleaseEvent(e);
        if (drop && board->isVisible() && board->rect().contains(pos.toPoint()))
            board->place(board->transform().inverted().map(pos), rotation);
    }

  public:
    explicit Palette(Board *canvas) : board(canvas) {}
    void cancel() {
        moving = armed = false;
        viewport()->setCursor(Qt::OpenHandCursor);
        angle = 0;
        board->preview({}, {}, angle);
    }
};

// Escape belongs to the field, not a window shortcut that would leave the
// editor open. Enter is handled by QLineEdit itself.
class CaptionEdit final : public ValueEdit {
    std::function<void()> cancel;
    void keyPressEvent(QKeyEvent *e) override {
        if (e->key() == Qt::Key_Escape) {
            e->accept();
            cancel();
            return;
        }
        ValueEdit::keyPressEvent(e);
    }

  public:
    explicit CaptionEdit(QWidget *parent) : ValueEdit(parent) {}
    void setCancel(std::function<void()> action) { cancel = std::move(action); }
};
// The canvas and library share the same schematic strokes. Local (0,0) is
// the middle of the two horizontal terminals, with the wiper below.
void symbol(QPainter &p, const QString &kind, int lead, bool active = false, const QString &color = {}) {
    p.save();
    const QColor ink("#e1e3e6");
    p.setPen(QPen(ink, 2.2, Qt::SolidLine, Qt::SquareCap, Qt::MiterJoin));
    p.setBrush(Qt::NoBrush);
    auto leads = [&](int gap) {
        p.drawLine(-lead, 0, -gap, 0);
        p.drawLine(gap, 0, lead, 0);
    };
    if (kind == "LED" || kind == "Diode") {
        leads(12);
        const QColor tint = ledTint(color);
        if (active)
            p.setBrush(tint);
        p.drawPolygon(QPolygonF{{-12, -13}, {12, 0}, {-12, 13}});
        p.drawLine(12, -13, 12, 13);
        if (kind == "Diode") {
            p.restore();
            return;
        }
        p.setPen(QPen(tint, 2));
        p.setBrush(tint);
        for (int x : {1, 13}) {
            p.drawLine(x, -14, x + 12, -26);
            p.drawPolygon(QPolygonF{{x + 12., -26}, {x + 6., -25}, {x + 11., -20}});
        }
    } else if (kind == "Resistor" || kind == "Potentiometer") {
        leads(24);
        p.drawRect(-24, -8, 48, 16);
        if (kind == "Potentiometer") {
            p.drawLine(0, 32, 0, 13);
            p.setBrush(ink);
            p.drawPolygon(QPolygonF{{0, 9}, {-4, 18}, {4, 18}});
        }
    } else if (kind == "Junction") {
        p.setBrush(ink);
        p.drawEllipse(QPoint(0, 0), 5, 5);
    } else if (kind == "Inductor") {
        leads(28);
        for (int x = -28; x < 28; x += 14)
            p.drawArc(QRect(x, -10, 14, 20), 0, 180 * 16);
    } else if (kind == "Pushbutton") {
        leads(20);
        p.drawEllipse(QPoint(-17, 0), 3, 3);
        p.drawEllipse(QPoint(17, 0), 3, 3);
        int contact = active ? -3 : -13;
        p.drawLine(-21, contact, 21, contact);
        p.drawLine(0, contact, 0, contact - 11);
        p.drawLine(-8, contact - 11, 8, contact - 11);
    } else if (kind == "Capacitor") {
        leads(5);
        for (int x : {-5, 5})
            p.drawLine(x, -16, x, 16);
    } else if (kind == "Buzzer") {
        leads(15);
        p.drawLine(-15, -15, -15, 15);
        p.drawArc(QRect(-45, -15, 60, 30), -90 * 16, 180 * 16);
        for (int radius : {10, 17})
            p.drawArc(QRect(-radius, -18 - radius, 2 * radius, 2 * radius), 50 * 16, 80 * 16);
    } else if (kind == "Battery") {
        leads(6);
        p.drawLine(-6, -17, -6, 17);
        p.drawLine(6, -9, 6, 9);
    } else if (kind == "Fuse") {
        leads(22);
        p.drawRect(-22, -10, 44, 20);
        p.drawLine(-22, 0, 22, 0);
    } else if (kind == "Switch") {
        leads(20);
        p.drawEllipse(QPoint(-17, 0), 3, 3);
        p.drawEllipse(QPoint(17, 0), 3, 3);
        p.drawLine(-17, 0, active ? 17 : 12, active ? 0 : -15);
    } else if (kind == "Photoresistor") {
        leads(24);
        p.drawRect(-24, -8, 48, 16);
        for (int x : {-8, 4}) {
            p.drawLine(x - 8, -24, x, -14);
            p.drawLine(x, -14, x - 6, -15);
            p.drawLine(x, -14, x - 1, -20);
        }
    } else if (kind == "Ground") {
        p.drawLine(0, 0, 0, 8);
        p.drawLine(-16, 8, 16, 8);
        p.drawLine(-10, 13, 10, 13);
        p.drawLine(-4, 18, 4, 18);
    }
    p.restore();
}

// Preserve the symbol center in existing layouts and on every quarter turn.
QPointF offset(const QString &kind) {
    if (kind == "Junction")
        return {27, 33};
    if (kind == "Ground")
        return {73, 48};
    return {73, kind == "Potentiometer" ? 42. : 56.};
}
int lead(const QString &kind) {
    if (kind == "Capacitor" || kind == "Battery")
        return 24;
    if (kind == "Inductor")
        return 44;
    if (kind == "LED" || kind == "Diode" || kind == "Buzzer")
        return 32;
    return 40;
}
QFont canvasFont(QFont font) {
    font.setPixelSize(14);
    return font;
}

QIcon symbolIcon(const QString &kind) {
    QPixmap image(112, 64);
    image.setDevicePixelRatio(2);
    image.fill(Qt::transparent);
    QPainter pen(&image);
    pen.setRenderHint(QPainter::Antialiasing);
    pen.translate(28, kind == "Potentiometer" ? 9 : 20);
    pen.scale(0.52, 0.52);
    symbol(pen, kind, 46);
    pen.end();
    QIcon icon(image);
    icon.addPixmap(image, QIcon::Selected);
    return icon;
}
} // namespace

Board::Board(QWidget *parent) : QWidget(parent) {
    setMinimumSize(320, 180);
    setFocusPolicy(Qt::StrongFocus);
    setMouseTracking(true);
    setAccessibleName("Uno circuit workspace");
}
void Board::load(const QJsonObject &data) {
    const auto next = data["graph"].toObject();
    // A successful drop already has final, integer-aligned geometry. Keep
    // exactly the paths displayed during the last pointer event.
    const bool dropping = !moving && !dragging.isEmpty() && graph["version"] == next["version"];
    const auto oldShapes = std::move(shapes);
    const bool adding = !moving && next["parts"].toObject().size() > oldShapes.size() &&
                        graph.value("wires") == next.value("wires") &&
                        graph.value("version") == next.value("version");
    dragging.clear();
    graph = next;
    catalog = data["pins"].toObject();
    components = data["components"].toObject();
    shapes.clear();
    for (const auto &id : catalog.keys())
        arrange(id, point(graph["layout"].toObject().value(id)));
    // An unrelated part must not reshuffle equal-cost tracks just because
    // its edges add new coordinates to the search grid.
    auto clearAddition = [&] {
        for (auto it = oldShapes.cbegin(); it != oldShapes.cend(); ++it) {
            const auto current = shapes.constFind(it.key());
            if (current == shapes.cend() || current->pose != it->pose || current->bounds != it->bounds ||
                current->captionBox != it->captionBox || current->ports.keys() != it->ports.keys())
                return false;
        }
        for (auto it = shapes.cbegin(); it != shapes.cend(); ++it) {
            if (oldShapes.contains(it.key()))
                continue;
            for (const auto &path : std::as_const(routes))
                if (Routing::intersects(path, it->bounds.adjusted(-10, -10, 10, 10)) ||
                    (!it->captionBox.isEmpty() &&
                     Routing::intersects(path, it->captionBox.adjusted(-6, -6, 6, 6))))
                    return false;
        }
        return true;
    };
    if (!dropping && !(adding && clearAddition())) {
        routes.clear();
        routeWires();
    }
    selection.intersect(QSet<QString>(shapes.keyBegin(), shapes.keyEnd()));
    marquee = {};
    boxBase.clear();
    panButton = Qt::NoButton;
    beforeDrag.clear();
    selected.clear();
    hovered.clear();
    unsetCursor();
    moving = false;
    update();
}
void Board::resetView() {
    pan = {};
    zoom = before ? 1. : defaultZoom;
    update();
}
void Board::showProposal(const Board &original, const QJsonObject &data) {
    before = &original;
    setAccessibleName("Circuit comparison");
    ensurePolished();
    load(data);
    zoom = 1;
    for (const Board *side : {before, static_cast<const Board *>(this)}) {
        for (const auto &shape : side->shapes)
            overview = overview.united(shape.bounds).united(shape.captionBox);
        for (const auto &route : side->routes)
            overview = overview.united(route.boundingRect().adjusted(-1, -1, 1, 1));
    }
    overview.adjust(-30, -30, 30, 30);

    // Compare normalized endpoints, never screen geometry. Rerouting an unchanged
    // connection around a new obstacle must not mark either endpoint as edited.
    auto changedWires = [&](const QJsonArray &from, const QJsonArray &to, QSet<int> &indices) {
        for (int i = 0; i < from.size(); ++i) {
            if (to.contains(from[i]))
                continue;
            indices.insert(i);
            for (const auto &pin : from[i].toArray())
                modified.insert(pin.toString().section('.', 0, 0));
        }
    };
    const auto old = original.graph["wires"].toArray(), next = graph["wires"].toArray();
    changedWires(old, next, removedWires);
    changedWires(next, old, addedWires);
    for (const auto &id : original.components.keys())
        if (!components.contains(id))
            removed.insert(id);
    for (const auto &id : components.keys()) {
        if (!original.components.contains(id))
            added.insert(id);
        else if (components.value(id) != original.components.value(id))
            modified.insert(id);
    }
    modified.subtract(added).subtract(removed);
}
double Board::fitScale() const {
    return std::min({width() / 800., height() / 410., maxScale});
}
QTransform Board::transform() const {
    if (!overview.isEmpty()) {
        const double scale = zoom * qMin(1.4, qMin(width() / overview.width(), height() / overview.height()));
        QTransform matrix;
        matrix.translate(width() / 2. + pan.x(), height() / 2. + pan.y());
        matrix.scale(scale, scale);
        return matrix.translate(-overview.center().x(), -overview.center().y());
    }
    const double s = std::min(maxScale, zoom * fitScale());
    QTransform matrix;
    matrix.translate(width() / 2. + pan.x(), height() / 2. + pan.y());
    matrix.scale(s, s);
    return matrix.translate(-400, -205);
}
int Board::angleOf(const QString &id) const {
    return (dragging.isEmpty() ? graph.value("rotations").toObject() : dragAngles).value(id).toInt();
}
void Board::arrange(const QString &id, QPointF origin) {
    Shape shape;
    const auto component = components[id].toObject();
    const auto kind = component["kind"].toString();
    const auto labels = catalog[id].toArray();
    const int angle = angleOf(id);
    const bool vertical = angle % 180;
    const bool uno = id == "uno";
    const int height = labels.size() == 5 ? 214 : 366;
    auto center = origin + (uno ? QPointF(79, height / 2) : offset(kind));
    shape.pose.translate(center.x(), center.y());
    shape.pose.rotate(angle);
    auto port = [&](int index, QPointF at, QPointF direction) {
        shape.ports.insert(labels[index].toString(),
                           {shape.pose.map(at), shape.pose.map(direction) - center});
    };
    if (uno) {
        shape.bounds = shape.pose.mapRect(QRectF(-79, -height / 2, 158, height));
        for (int i = 0; i < labels.size(); ++i) {
            const int side = i < 12 ? 1 : -1;
            port(i, QPointF(side * 79, 51 - height / 2 + (i % 12) * (height == 214 ? 34 : 27)),
                 QPointF(side, 0));
        }
    } else {
        const int span = lead(kind);
        if (kind == "Junction") {
            port(0, {}, {});
            shape.bounds = QRectF(center - QPointF(10, 10), QSizeF(20, 20));
        } else if (kind == "Ground") {
            port(0, {}, {0, -1});
            shape.bounds = shape.pose.mapRect(QRectF(-18, 0, 36, 21));
        } else {
            port(0, QPointF(-span, 0), {-1, 0});
            port(labels.size() - 1, QPointF(span, 0), {1, 0});
            if (labels.size() == 3)
                port(1, {0, 32}, {0, 1});
            int top = kind == "Buzzer"
                          ? 37
                          : (kind == "LED" || kind == "Photoresistor" || kind == "Pushbutton" ? 28 : 23);
            int bottom = labels.size() == 3 ? 32 : 18;
            shape.bounds = shape.pose.mapRect(QRectF(-span, -top, 2 * span, top + bottom));
        }
        // Labels show the reference designator and any value, never the
        // descriptive part name: SW1, GND1, R1 220 Ω, LED1 Red.
        auto caption = kind == "Junction" ? QString() : formatted(component);
        shape.caption = caption.isEmpty() ? id : id + "  " + caption;
        const QFontMetricsF metrics(canvasFont(font()));
        const double idWidth = metrics.horizontalAdvance(id);
        const double valueWidth = caption.isEmpty() ? 0. : metrics.horizontalAdvance("  " + caption);
        const double width = idWidth + valueWidth + 4;
        // Keep text upright, on the side opposite the wiper and away from
        // terminal exits. Ground has only a single outward connection.
        shape.captionBox = QRectF(0, 0, width, 21);
        if (kind == "Ground" ? !vertical : vertical) {
            const double x = angle == 270 ? shape.bounds.left() - width - 7 : shape.bounds.right() + 7;
            shape.captionBox.moveTo(x, center.y() - 10);
        } else {
            const double y = angle == 180 ? shape.bounds.bottom() + 4 : shape.bounds.top() - 25;
            shape.captionBox.moveTo(center.x() - width / 2, y);
        }
        // Draw-centered text starts inside the padded box. Each half is a
        // separate double-click target for the name and the value.
        const double left = shape.captionBox.left() + (width - metrics.horizontalAdvance(shape.caption)) / 2;
        shape.idBox = QRectF(left, shape.captionBox.top(), idWidth, 21);
        if (valueWidth > 0)
            shape.valueBox = QRectF(left + idWidth, shape.captionBox.top(), valueWidth, 21);
    }
    shapes.insert(id, shape);
}
QRectF Board::body(const QString &id) const {
    const auto shape = shapes.constFind(id);
    return shape->bounds.united(shape->captionBox);
}
QPointF Board::pin(const QString &name) const {
    return shapes.constFind(name.section('.', 0, 0))->ports.value(name.section('.', 1, 1)).point;
}

void Board::routeWires(bool preview) {
    const auto wires = graph["wires"].toArray();
    routes.resize(wires.size());
    QList<int> routed, pending;
    QList<double> lengths(wires.size());
    QList<QRectF> movingBoxes;
    if (preview) {
        for (const auto &id : std::as_const(selection)) {
            const auto shape = shapes.constFind(id);
            movingBoxes.append(shape->bounds.adjusted(-10, -10, 10, 10));
            if (!shape->captionBox.isEmpty())
                movingBoxes.append(shape->captionBox.adjusted(-6, -6, 6, 6));
        }
    }
    for (int i = 0; i < wires.size(); ++i) {
        const auto wire = wires[i].toArray();
        const auto a = wire[0].toString(), b = wire[1].toString();
        // Reserve stationary tracks first so changed wires still account for
        // their spacing and shared pins. A moving body or label can also
        // displace a wire with two stationary endpoints.
        if (preview && !selection.contains(a.section('.', 0, 0)) &&
            !selection.contains(b.section('.', 0, 0))) {
            auto clear = [&](const QPolygonF &path) {
                return std::none_of(movingBoxes.cbegin(), movingBoxes.cend(),
                                    [&](const QRectF &box) { return Routing::intersects(path, box); });
            };
            if (clear(beforeDrag.at(i)))
                routes[i] = beforeDrag.at(i);
            if (clear(routes.at(i))) {
                routed.append(i);
                continue;
            }
        }
        lengths[i] = (pin(a) - pin(b)).manhattanLength();
        pending.append(i);
    }
    // Route shorter pending connections first, breaking ties by wire order.
    std::stable_sort(pending.begin(), pending.end(), [&](int a, int b) { return lengths[a] < lengths[b]; });
    for (int i : pending) {
        const auto wire = wires[i].toArray();
        const auto a = wire[0].toString(), b = wire[1].toString();
        auto port = [&](const QString &name) {
            return shapes.constFind(name.section('.', 0, 0))->ports.value(name.section('.', 1, 1));
        };
        QList<QRectF> boxes;
        for (auto it = shapes.cbegin(); it != shapes.cend(); ++it) {
            if (a != it.key() + ".J" && b != it.key() + ".J")
                boxes.append(it->bounds.adjusted(-10, -10, 10, 10));
            if (!it->captionBox.isEmpty())
                boxes.append(it->captionBox.adjusted(-6, -6, 6, 6));
        }
        QList<QPolygonF> occupied, shared;
        for (int other : routed) {
            const auto pair = wires[other].toArray();
            if (pair.contains(a) || pair.contains(b))
                shared.append(routes[other]);
            else
                occupied.append(routes[other]);
        }
        routes[i] = Routing::route(port(a), port(b), boxes, occupied, routes[i], shared, preview);
        routed.append(i);
    }
    markBranches();
}
void Board::markBranches() {
    // Walk common runs from explicit shared pins only. A geometric
    // crossing, even at a corner, cannot introduce a connection.
    branches.clear();
    QMap<QString, QList<QPolygonF>> incident;
    const auto wires = graph["wires"].toArray();
    for (int i = 0; i < wires.size(); ++i) {
        auto path = routes.at(i);
        for (int side : {0, 1}) {
            const auto name = wires[i].toArray()[side].toString();
            if (side)
                std::reverse(path.begin(), path.end());
            auto &others = incident[name];
            for (const auto &other : std::as_const(others)) {
                int k = 1;
                const int count = std::min(path.size(), other.size());
                while (k < count && path[k] == other[k])
                    ++k;
                if (k == count)
                    continue;
                auto turn = path[k - 1];
                const auto a = path[k] - turn, b = other[k] - turn;
                if (QPointF::dotProduct(a, b) > 0)
                    turn += a.manhattanLength() < b.manhattanLength() ? a : b;
                if (turn != path.first() && !branches.contains(name, turn))
                    branches.insert(name, turn);
            }
            others.append(path);
        }
    }
}
bool Board::illuminated(const QString &id) const {
    if (panel.isEmpty())
        return (id == "led" && light.value_or(false)) || (id == "sw" && pressed.value_or(false));
    auto input = panel.value("inputs").toObject().value(id);
    if (input.isObject())
        return closed & (1u << input.toObject()["pin"].toInt());
    auto output = panel.value("outputs").toObject().value(id);
    return output.isDouble() && (lit & (1u << output.toInt()));
}
void Board::indicate(std::optional<bool> input, std::optional<bool> output) {
    pressed = input;
    light = output;
    update();
}
QPoint Board::placed(QPointF center) const {
    return freePlacement ? center.toPoint() : (center / spacing).toPoint() * spacing;
}
void Board::preview(const QString &kind, QPointF at, int angle) {
    previewAngle = angle;
    previewKind = rect().contains(at.toPoint()) ? kind : QString();
    previewPoint = placed(transform().inverted().map(at));
    update();
}
void Board::paintEvent(QPaintEvent *) {
    QPainter p(this);
    p.fillRect(rect(), QColor("#131416"));
    if (graph.isEmpty())
        return;
    p.setTransform(transform());
    drawGrid(p);
    if (before && view == View::Before)
        before->draw(p);
    else
        draw(p, before && view == View::Changes ? this : nullptr);
    if (!marquee.isEmpty()) {
        p.setPen(QPen(QColor("#98cbe8"), 0));
        p.setBrush(QColor(115, 180, 225, 36));
        p.drawRect(marquee);
    }
    if (!previewKind.isEmpty()) {
        p.setRenderHint(QPainter::Antialiasing);
        p.translate(previewPoint);
        p.rotate(previewAngle);
        p.setOpacity(0.8);
        symbol(p, previewKind, lead(previewKind));
    }
}
void Board::drawGrid(QPainter &p) {
    const auto visible = p.worldTransform().inverted().mapRect(QRectF(p.viewport()));
    // Thin out very dense overview grids while keeping dots on snap coordinates.
    const double step = spacing * std::ceil(3. / (spacing * p.worldTransform().m11()));
    const double left = std::floor(visible.left() / step) * step;
    const double top = std::floor(visible.top() / step) * step;
    QPolygonF row;
    for (double x = left; x <= visible.right(); x += step)
        row.append(QPointF(x, top));
    p.setPen(QPen(QColor("#43464b"), 0));
    for (double y = top; y <= visible.bottom(); y += step) {
        p.drawPoints(row);
        row.translate(0, step);
    }
}
void Board::draw(QPainter &p, const Board *diff) const {
    // At overview scale the pin labels would be less than nine pixels high.
    const bool detail = p.combinedTransform().m11() >= 0.58;
    p.setRenderHint(QPainter::Antialiasing, detail);
    QSet<QString> connected;
    const auto wires = graph["wires"].toArray();
    // A narrow break under the upper stroke distinguishes a crossing from a junction.
    auto stroke = [&](int i, const QColor &color) {
        p.setPen(QPen(QColor("#131416"), 7, Qt::SolidLine, Qt::RoundCap, Qt::RoundJoin));
        p.drawPolyline(routes[i]);
        p.setPen(QPen(color, 2, Qt::SolidLine, Qt::RoundCap, Qt::RoundJoin));
        p.drawPolyline(routes[i]);
    };
    if (diff) {
        p.setPen(QPen(QColor("#da7178"), 2.5, Qt::DashLine, Qt::RoundCap, Qt::RoundJoin));
        for (int i : removedWires)
            p.drawPolyline(before->routes.value(i));
        p.save();
        p.setOpacity(.55);
        before->drawParts(p, {}, diff, true);
        p.restore();
    }
    QList<int> highlights;
    for (int i = 0; i < wires.size(); ++i) {
        const auto w = wires[i].toArray();
        connected.insert(w[0].toString());
        connected.insert(w[1].toString());
        if ((diff && addedWires.contains(i)) || (!selected.isEmpty() && w.contains(selected)))
            highlights.append(i);
        else if (w.contains("uno.GND"))
            stroke(i, QColor("#939ca6"));
        else if (w.contains("uno.5V") || w.contains("uno.3V3"))
            stroke(i, QColor("#d7998c"));
        else
            stroke(i, QColor("#93b3c6"));
    }
    // Keep the selected connection visible along a shared run.
    for (int i : highlights)
        stroke(i, QColor(diff ? "#52dc99" : "#f2cc93"));
    p.setPen(Qt::NoPen);
    for (auto it = branches.cbegin(); it != branches.cend(); ++it) {
        p.setBrush(QColor(it.key() == selected ? "#f2cc93" : "#b4c5ce"));
        p.drawEllipse(it.value(), 3.8, 3.8);
    }
    if (!selected.isEmpty()) {
        p.setPen(QPen(QColor("#f2cc93"), 1.5, Qt::DashLine));
        p.drawLine(pin(selected), hovered.isEmpty() ? pointer : pin(hovered));
    }
    drawParts(p, connected, diff, false);
}
void Board::drawParts(QPainter &p, const QSet<QString> &connected, const Board *diff, bool ghosts) const {
    const bool detail = p.combinedTransform().m11() >= 0.58;
    p.setFont(canvasFont(p.font()));
    for (auto it = shapes.cbegin(); it != shapes.cend(); ++it) {
        const auto id = it.key();
        if (ghosts && !diff->removed.contains(id))
            continue;
        if (diff && (ghosts || diff->added.contains(id) || diff->modified.contains(id))) {
            const bool addedPart = diff->added.contains(id);
            QColor accent(ghosts ? "#ff7d87" : addedPart ? "#219961" : "#68b4ff");
            auto box = body(id).adjusted(-10, -7, 10, 8);
            if (ghosts)
                box.adjust(-4, -4, 4, 4);
            auto fill = ghosts ? QColor(147, 26, 42, 96) : accent;
            if (!ghosts)
                fill.setAlpha(20);
            accent.setAlpha(190);
            p.setBrush(fill);
            p.setPen(QPen(accent, 2, ghosts ? Qt::DashLine : Qt::SolidLine));
            p.drawRoundedRect(box, 4, 4);
        }
        const auto component = components[id].toObject();
        const auto kind = component["kind"].toString();
        const bool uno = id == "uno";
        if (!diff && selection.contains(id)) {
            p.setBrush(QColor(159, 190, 212, 14));
            p.setPen(QPen(QColor("#8da8ba"), 1, Qt::DashLine));
            p.drawRect(it->bounds.adjusted(-7, -5, 7, 6));
        }
        p.save();
        p.setTransform(it->pose, true);
        if (uno) {
            const bool kit = it->ports.size() == 5;
            const int height = kit ? 214 : 366;
            const QRectF block(-61, -height / 2, 122, height);
            p.setPen(QPen(QColor("#c1c5ca"), 1.8));
            p.setBrush(QColor("#1d1f22"));
            p.drawRect(block);
            p.fillRect(QRectF(block.left() + 1, block.top() + 1, block.width() - 2, 33), QColor("#2d3034"));
            if (detail) {
                p.setPen(QColor("#f2f3f4"));
                p.save();
                p.translate(0, block.top() + 17);
                const int angle = angleOf(id);
                if (angle == 90 || angle == 180)
                    p.rotate(180);
                p.drawText(QRectF(-61, -17, 122, 34), Qt::AlignCenter, kind);
                p.restore();
                if (kit) {
                    p.translate(block.left() + 24, block.center().y() + 15);
                    p.rotate(-90);
                    p.setPen(QColor("#a0a5ab"));
                    p.drawText(QRectF(-75, -12, 150, 24), Qt::AlignCenter, "ATmega328P");
                }
            }
        } else if (kind != "Junction") {
            symbol(p, kind, lead(kind), illuminated(id), component["value"].toObject()["color"].toString());
        }
        p.restore();
        if (detail && !uno) {
            p.setPen(QColor("#edeef0"));
            p.drawText(it->captionBox, Qt::AlignCenter | Qt::TextDontClip, it->caption);
        }
        p.save();
        if (uno && it->bounds.width() > it->bounds.height()) {
            QFont compact = p.font();
            compact.setPixelSize(12);
            p.setFont(compact);
        }
        for (auto terminalIt = it->ports.cbegin(); terminalIt != it->ports.cend(); ++terminalIt) {
            const auto name = id + "." + terminalIt.key();
            const auto at = terminalIt->point, outward = terminalIt->outward;
            if (uno) {
                p.setPen(QPen(QColor("#dadddf"), 2));
                p.drawLine(at, at - outward * 18);
            }
            const bool chosen = selected == name;
            const QColor terminal(chosen ? "#f2cc93" : "#d3d6da");
            p.setPen(QPen(terminal, 1.7));
            p.setBrush(chosen || connected.contains(name) ? terminal : QColor("#131416"));
            p.drawEllipse(at, 3.75, 3.75);
            if (chosen || hovered == name) {
                p.setBrush(Qt::NoBrush);
                p.drawEllipse(at, 8.5, 8.5);
            }
            if (!detail || kind == "Junction" || kind == "Ground")
                continue;
            QColor pinLabel(uno ? "#e3e5e8" : "#bdc1c6");
            pinLabel.setAlpha(205);
            p.setPen(pinLabel);
            const QPointF label =
                uno ? at - outward * 39 : at + (outward.x() ? QPointF(0, -14) : QPointF(14, 0));
            p.drawText(QRectF(label - QPointF(18, 10), QSizeF(36, 20)), Qt::AlignCenter, terminalIt.key());
        }
        p.restore();
    }
}
QString Board::pinAt(QPointF pos) const {
    for (auto it = catalog.begin(); it != catalog.end(); ++it) {
        if (!body(it.key()).adjusted(-13, -13, 13, 13).contains(pos))
            continue;
        for (const auto &v : it.value().toArray()) {
            const auto name = it.key() + "." + v.toString();
            if (QLineF(pin(name), pos).length() <= 13)
                return name;
        }
    }
    return {};
}
void Board::keyPressEvent(QKeyEvent *e) {
    if (e->key() != Qt::Key_Space)
        return QWidget::keyPressEvent(e);
    spaceHeld = true;
}
void Board::keyReleaseEvent(QKeyEvent *e) {
    if (e->key() != Qt::Key_Space)
        return QWidget::keyReleaseEvent(e);
    if (!e->isAutoRepeat())
        spaceHeld = false;
}
void Board::focusOutEvent(QFocusEvent *e) {
    spaceHeld = false;
    QWidget::focusOutEvent(e);
}
void Board::leaveEvent(QEvent *) {
    hovered.clear();
    unsetCursor();
    update();
}
void Board::mousePressEvent(QMouseEvent *e) {
    if (moving)
        return;
    if (e->button() == Qt::MiddleButton || ((before || spaceHeld) && e->button() == Qt::LeftButton)) {
        moving = true;
        panButton = e->button();
        start = e->position();
        return;
    }
    if (before)
        return;
    auto pos = transform().inverted().map(e->position());
    if (e->button() == Qt::RightButton && panel.isEmpty()) {
        const auto name = pinAt(pos);
        if (name.isEmpty())
            return;
        const auto wires = graph["wires"].toArray();
        QJsonArray kept;
        for (const auto &wire : wires)
            if (!wire.toArray().contains(name))
                kept.append(wire);
        if (kept.size() != wires.size()) {
            auto next = graph;
            next["wires"] = kept;
            edit(next);
        }
        return;
    }
    if (e->button() != Qt::LeftButton)
        return;
    if (!panel.isEmpty()) {
        auto inputs = panel.value("inputs").toObject();
        for (auto id : inputs.keys()) {
            if (!body(id).contains(pos))
                continue;
            auto contact = inputs[id].toObject();
            quint16 mask = 1u << contact["pin"].toInt();
            if (contact["toggle"].toBool() || e->modifiers().testFlag(Qt::ShiftModifier))
                closed ^= mask;
            else {
                held = mask;
                closed |= mask;
            }
            update();
            break;
        }
        return;
    }
    const bool toggle = e->modifiers() & (Qt::ControlModifier | Qt::ShiftModifier);
    auto name = toggle ? QString() : pinAt(pos);
    if (!name.isEmpty()) {
        if (selected.isEmpty()) {
            selected = name;
            pointer = pos;
            QStringList neighbors;
            for (auto item : graph["wires"].toArray()) {
                auto pair = item.toArray();
                if (pair.contains(name))
                    neighbors << pair[pair[0].toString() == name ? 1 : 0].toString();
            }
            auto text = "From " + name + "   ·   Choose another pin";
            if (!neighbors.isEmpty())
                text +=
                    "   ·   Wired to " + neighbors.mid(0, 4).join(", ") + (neighbors.size() > 4 ? " …" : "");
            hint(text);
        } else {
            auto a = selected, b = name;
            selected.clear();
            if (a == b) {
                hint({});
                update();
                return;
            }
            if (a > b)
                std::swap(a, b);
            QJsonArray wire{a, b};
            auto wires = graph["wires"].toArray();
            int i = 0;
            while (i < wires.size() && wires[i].toArray() != wire)
                ++i;
            if (i == wires.size())
                wires.append(wire);
            else
                wires.removeAt(i);
            auto next = graph;
            next["wires"] = wires;
            edit(next);
        }
        update();
        return;
    }
    selected.clear();
    hint({});
    start = e->position();
    delta = {};
    collapse = false;
    for (const auto &id : catalog.keys()) {
        if (!body(id).contains(pos))
            continue;
        if (toggle && selection.remove(id)) {
            selectionChanged();
            return;
        }
        collapse = !toggle && selection.contains(id) && selection.size() > 1;
        if (!toggle && !selection.contains(id))
            selection.clear();
        selection.insert(id);
        dragging = id;
        dragCenter = shapes.value(id).pose.map(QPointF());
        dragAngles = graph.value("rotations").toObject();
        beforeDrag = routes;
        moving = true;
        selectionChanged();
        return;
    }
    moving = true;
    boxBase = toggle ? selection : QSet<QString>();
    selection = boxBase;
    selectionChanged();
}
void Board::previewDrag() {
    const auto layout = graph["layout"].toObject();
    for (const auto &id : std::as_const(selection))
        arrange(id, point(layout.value(id)) + delta.toPoint());
    if (selection.size() == shapes.size() && dragAngles == graph.value("rotations").toObject()) {
        routes = beforeDrag;
        for (auto &path : routes)
            path.translate(delta.toPoint());
        markBranches();
    } else {
        routeWires(true);
    }
    update();
}
void Board::mouseMoveEvent(QMouseEvent *e) {
    if (!moving) {
        if (before)
            return;
        pointer = transform().inverted().map(e->position());
        if (!selected.isEmpty())
            update();
        const auto name = pinAt(pointer);
        if (hovered != name) {
            hovered = name;
            setCursor(name.isEmpty() ? Qt::ArrowCursor : Qt::PointingHandCursor);
            update();
        }
        return;
    }
    if (panButton != Qt::NoButton) {
        pan += e->position() - start;
        start = e->position();
    } else if (dragging.isEmpty()) {
        marquee = transform().inverted().mapRect(QRectF(start, e->position()).normalized());
        auto picked = boxBase;
        for (auto it = shapes.cbegin(); it != shapes.cend(); ++it)
            if (marquee.intersects(it->bounds))
                picked.insert(it.key());
        if (picked != selection) {
            selection = picked;
            selectionChanged();
        }
    } else {
        const auto offset = (e->position() - start) / transform().m11();
        // A click on a legacy off-grid part must leave its position untouched.
        const auto shift =
            offset.toPoint().isNull() ? QPoint() : placed(dragCenter + offset) - dragCenter.toPoint();
        if (shift != delta.toPoint()) {
            delta = shift;
            collapse = false;
            previewDrag();
        }
    }
    update();
}
void Board::mouseReleaseEvent(QMouseEvent *e) {
    if (held && e->button() == Qt::LeftButton) {
        closed &= ~held;
        held = 0;
        update();
    }
    if (!moving || e->button() != (panButton == Qt::NoButton ? Qt::LeftButton : panButton))
        return;
    mouseMoveEvent(e);
    moving = false;
    panButton = Qt::NoButton;
    marquee = {};
    boxBase.clear();
    update();
    if (dragging.isEmpty())
        return;
    if (collapse) {
        selection = {dragging};
        selectionChanged();
    }
    auto next = graph;
    auto layout = next["layout"].toObject();
    for (const auto &id : std::as_const(selection)) {
        const auto pos = point(layout.value(id)).toPoint() + delta.toPoint();
        layout[id] = QJsonArray{pos.x(), pos.y()};
    }
    next["layout"] = layout;
    if (dragAngles != graph.value("rotations").toObject()) {
        next["version"] = 2;
        if (dragAngles.isEmpty())
            next.remove("rotations");
        else
            next["rotations"] = dragAngles;
    }
    if (next != graph)
        edit(next);
    if (!dragging.isEmpty()) {
        // No change, or validation rejected the entire gesture.
        dragging.clear();
        for (const auto &id : std::as_const(selection))
            arrange(id, point(graph["layout"].toObject().value(id)));
        routes = std::move(beforeDrag);
        markBranches();
    }
}
void Board::mouseDoubleClickEvent(QMouseEvent *e) {
    if (spaceHeld)
        return mousePressEvent(e);
    if (e->button() != Qt::LeftButton || moving || !panel.isEmpty())
        return;
    const auto pos = transform().inverted().map(e->position());
    for (auto it = shapes.cbegin(); it != shapes.cend(); ++it) {
        const bool valuePart = it->valueBox.contains(pos);
        if (!valuePart && !it->idBox.contains(pos))
            continue;
        if (labelEdit)
            labelEdit(it.key(), valuePart);
        e->accept();
        return;
    }
}
void Board::wheelEvent(QWheelEvent *e) {
    const auto anchor = transform().inverted().map(e->position());
    const double limit = before ? 64. : std::min(4., maxScale / fitScale());
    zoom = std::clamp(std::min(zoom, limit) * (e->angleDelta().y() > 0 ? 1.12 : 1. / 1.12), 0.35, limit);
    pan += e->position() - transform().map(anchor);
    update();
}
Circuit::Circuit() {
    auto panes = new QVBoxLayout(this);
    panes->setContentsMargins(0, 0, 0, 0);
    editorPane = new QWidget;
    panes->addWidget(editorPane);
    auto canvas = new QVBoxLayout(editorPane);
    canvas->setContentsMargins(0, 0, 0, 0);
    canvas->setSpacing(0);
    auto tools = new QHBoxLayout;
    tools->setContentsMargins(12, 5, 12, 5);
    tools->setSpacing(4);
    canvas->addLayout(tools);
    board = new Board(this);
    setFocusProxy(board);
    auto field = new CaptionEdit(board);
    captionEdit = field;
    field->setObjectName("captionEdit");
    field->setAccessibleName("Part label");
    field->setMaxLength(32);
    field->setCancel([this] { cancelCaption(); });
    field->hide();
    connect(field, &QLineEdit::editingFinished, this, &Circuit::commitCaption);
    connect(field, &QLineEdit::textChanged, this, [this] {
        auto edit = static_cast<ValueEdit *>(captionEdit);
        const auto kind = board->components.value(captionId).toObject()["kind"].toString();
        const auto hints = !captionValue || kind == "LED" ? std::pair<QString, QString>{}
                                                          : valueHints(quantity(kind), captionEdit->text());
        edit->setHints(hints.first, hints.second);
    });
    auto button = [&](const QString &label, auto action) {
        auto b = new QPushButton(label);
        b->setObjectName("flat");
        connect(b, &QPushButton::clicked, this, action);
        tools->addWidget(b);
        return b;
    };
    undo = button("Undo", [this] {
        if (!history.empty())
            apply(history.takeLast(), false);
    });
    undo->setToolTip("Undo wiring edit · Ctrl+Z");
    new QShortcut(
        QKeySequence::Undo, this, [this] { (reviewing() ? decline : undo)->click(); },
        Qt::WidgetWithChildrenShortcut);
    rotate = button("Rotate", [this] {
        if (active() || (board->moving && board->dragging.isEmpty()))
            return;
        auto next = graph();
        auto angles = board->moving ? board->dragAngles : next.value("rotations").toObject();
        for (const auto &id : std::as_const(board->selection)) {
            if (board->components.value(id).toObject()["kind"] == "Junction")
                continue;
            int degrees = (angles.value(id).toInt() + 90) % 360;
            if (degrees)
                angles[id] = degrees;
            else
                angles.remove(id);
        }
        if (board->moving) {
            board->collapse = false;
            board->dragAngles = angles;
            board->previewDrag();
            return;
        }
        if (angles.isEmpty())
            next.remove("rotations");
        else
            next["rotations"] = angles;
        next["version"] = 2;
        apply(next, true);
    });
    rotate->setToolTip("Rotate selected parts 90° clockwise · R also works while dragging");
    new QShortcut(QKeySequence(Qt::Key_R), board, [this] { rotate->click(); }, Qt::WidgetShortcut);
    button("Reset view", [this] { board->resetView(); });
    tools->addStretch();
    pause = button("Pause", [this] { pause->setText(pause->isChecked() ? "Resume" : "Pause"); });
    pause->setCheckable(true);
    restart = button("Restart", [] {});
    pause->hide();
    restart->hide();
    clear = button("Clear wires", [this] {
        auto next = graph();
        next["wires"] = QJsonArray{};
        apply(next, true);
    });
    message = new QLabel;
    message->setTextFormat(Qt::PlainText);
    message->setWordWrap(true);
    message->setContentsMargins(14, 7, 14, 7);
    canvas->addWidget(board, 1);
    auto hints = new QHBoxLayout;
    hints->addWidget(message, 1);
    freeMode = new QPushButton("Free placement");
    freeMode->setObjectName("flat");
    freeMode->setCheckable(true);
    freeMode->setToolTip("Turn on to place and move parts between grid dots");
    connect(freeMode, &QPushButton::toggled, board, [this](bool enabled) { board->freePlacement = enabled; });
    hints->addWidget(freeMode);
    hints->setContentsMargins(0, 0, 12, 0);
    canvas->addLayout(hints);
    auto replay = new QHBoxLayout;
    replay->setContentsMargins(14, 0, 14, 7);
    time = new QLabel;
    time->setObjectName("muted");
    slider = new QSlider(Qt::Horizontal);
    slider->setAccessibleName("Measured button sequence in milliseconds");
    slider->setRange(0, 3999);
    replay->addWidget(time);
    replay->addWidget(slider, 1);
    canvas->addLayout(replay);
    connect(slider, &QSlider::valueChanged, this, [this] { scrub(); });
    board->edit = [this](QJsonObject next) { apply(next, true); };
    board->labelEdit = [this](const QString &id, bool valuePart) { editCaption(id, valuePart); };
    board->hint = [this](QString text) {
        if (contextChanged)
            contextChanged();
        if (text.isEmpty() && !description.value("interactive").toObject().isEmpty())
            text = "F5 to simulate · " + pinModes(description);
        message->setText(text.isEmpty() ? (issue().isEmpty() ? instructions : issue()) : text);
    };
    buildLibrary();

    board->place = [this](QPointF at, int angle) { addPart(at, angle); };
    new QShortcut(QKeySequence::Copy, board, [this] { copyParts(); }, Qt::WidgetShortcut);
    new QShortcut(QKeySequence::Paste, board, [this] { pasteParts(); }, Qt::WidgetShortcut);
    new QShortcut(
        QKeySequence::Cut, board,
        [this] {
            copyParts();
            removePart();
        },
        Qt::WidgetShortcut);
    new QShortcut(
        QKeySequence::SelectAll, board,
        [this] {
            if (active() || board->moving)
                return;
            board->selection = QSet<QString>(board->shapes.keyBegin(), board->shapes.keyEnd());
            board->selectionChanged();
        },
        Qt::WidgetShortcut);
    board->selectionChanged = [this] {
        if (contextChanged)
            contextChanged();
        showProperties();
        if (showLibrary && !board->selection.isEmpty())
            showLibrary();
    };
    new QShortcut(QKeySequence::Delete, board, [this] { remove->click(); }, Qt::WidgetShortcut);
}

void Circuit::buildLibrary() {
    partsPane = new QWidget(this);
    auto stack = new QVBoxLayout(partsPane);
    stack->setContentsMargins(0, 0, 0, 0);
    library = new QWidget;
    stack->addWidget(library);
    new QShortcut(QKeySequence::Undo, library, [this] { undo->click(); }, Qt::WidgetWithChildrenShortcut);
    auto layout = new QVBoxLayout(library);
    layout->setContentsMargins(14, 14, 14, 14);
    layout->setSpacing(10);
    auto hint = new QLabel("Drag onto the schematic · R to rotate · Enter to place · Double-click a label to "
                           "edit its value or name");
    hint->setObjectName("muted");
    hint->setWordWrap(true);
    layout->addWidget(hint);
    auto list = new Palette(board);
    palette = list;
    cancelPlacement = [list] { list->cancel(); };
    palette->setObjectName("parts");
    palette->setAccessibleName("Component type");
    palette->setIconSize(QSize(56, 32));
    palette->setVerticalScrollMode(QAbstractItemView::ScrollPerPixel);
    palette->viewport()->setCursor(Qt::OpenHandCursor);
    connect(palette, &QListWidget::itemActivated, this, [this] { addPart(); });
    layout->addWidget(palette, 1);
    auto help = new QLabel;
    help->setObjectName("muted");
    help->setWordWrap(true);
    layout->addWidget(help);
    connect(palette, &QListWidget::currentTextChanged, this, [help](const QString &kind) {
        if (kind == "LED" || kind == "Diode")
            help->setText("A is the anode. The bar marks K, the cathode.");
        else if (kind == "Resistor")
            help->setText("Pins 1 and 2 are interchangeable. Select a resistor to set its value.");
        else if (kind == "Potentiometer")
            help->setText("Pins 1 and 2 are the ends of the resistor. W is the moving contact.");
        else if (kind == "Pushbutton")
            help->setText("Normally open. Pressing the button connects A and B.");
        else if (kind == "Buzzer")
            help->setText("The buzzer has a positive (+) and a negative (−) terminal.");
        else if (kind == "Battery")
            help->setText("+ is the positive terminal. Select the battery to set its voltage.");
        else if (kind == "Fuse")
            help->setText("The fuse opens above its current rating. Select it to set the rating.");
        else if (kind == "Switch")
            help->setText("A toggle switch connects A and B when closed.");
        else if (kind == "Photoresistor")
            help->setText("Resistance falls as light increases. Select it to set a nominal value.");
        else if (kind == "Ground")
            help->setText("A ground reference. Wire its terminal to the Uno GND pin.");
        else if (kind == "Junction")
            help->setText("Connect several wires to this point. Crossings alone do not connect.");
        else if (kind == "Inductor")
            help->setText("The coil represents inductance, measured in henries.");
        else
            help->setText("The two plates represent a nonpolarized capacitor. Either pin can go first.");
    });
    auto heading = new QLabel("PROPERTIES");
    heading->setObjectName("section");
    layout->addWidget(heading);
    auto row = new QHBoxLayout;
    layout->addLayout(row);
    instances = new QComboBox;
    instances->setAccessibleName("Selected part");
    instances->setPlaceholderText("Select a part");
    instances->setSizeAdjustPolicy(QComboBox::AdjustToMinimumContentsLengthWithIcon);
    row->addWidget(instances, 1);
    remove = new QPushButton("Remove");
    connect(remove, &QPushButton::clicked, this, &Circuit::removePart);
    row->addWidget(remove);
    remove->setToolTip("Remove selected parts and their wires · Delete");
    auto fields = new QHBoxLayout;
    layout->addLayout(fields);
    propertyName = new QLabel;
    fields->addWidget(propertyName);
    value = new QComboBox;
    value->setSizeAdjustPolicy(QComboBox::AdjustToMinimumContentsLengthWithIcon);
    value->setInsertPolicy(QComboBox::NoInsert);
    value->setEditable(true);
    auto edit = new ValueEdit;
    value->setLineEdit(edit);
    // setLineEdit() installs an inline completer, so disable completion after it.
    value->setCompleter(nullptr);
    edit->setMaxLength(32);
    fields->addWidget(value, 1);
    connect(edit, &QLineEdit::textChanged, this, &Circuit::previewValue);
    connect(instances, &QComboBox::currentIndexChanged, this, [this] {
        board->selection.clear();
        if (instances->currentIndex() >= 0)
            board->selection.insert(instances->currentData().toString());
        showProperties();
    });
    connect(value, &QComboBox::activated, this, &Circuit::changeValue);
    connect(edit, &QLineEdit::editingFinished, this, &Circuit::changeValue);
}

QString Circuit::commonKind() const {
    QString kind;
    for (const auto &id : std::as_const(board->selection)) {
        const auto current = board->components.value(id).toObject()["kind"].toString();
        if (!kind.isEmpty() && current != kind)
            return {};
        kind = current;
    }
    return kind;
}
void Circuit::showProperties() {
    const auto &ids = board->selection;
    const auto id = ids.isEmpty() ? QString() : *ids.cbegin();
    const QSignalBlocker guard(instances);
    instances->setPlaceholderText(ids.size() > 1 ? QString("%1 selected").arg(ids.size()) : "Select a part");
    instances->setCurrentIndex(ids.size() == 1 ? instances->findData(id) : -1);
    board->update();
    remove->setEnabled(!active() && ids.size() > ids.contains("uno"));
    const auto kind = commonKind();
    rotate->setEnabled(!active() && !ids.isEmpty() && kind != "Junction");
    const auto component = board->components.value(id).toObject();
    const bool mixed = std::any_of(ids.cbegin(), ids.cend(), [&](const QString &other) {
        return board->components.value(other).toObject()["value"] != component["value"];
    });
    const auto q = quantity(kind);
    const bool led = kind == "LED";
    const bool editable = led || !q.key.isEmpty();
    propertyName->setVisible(editable);
    value->setVisible(editable);
    if (!editable) {
        static_cast<ValueEdit *>(value->lineEdit())->setHints({}, {});
        return;
    }
    const QSignalBlocker block(value), line(value->lineEdit());
    propertyName->setText(led ? "Color" : q.label);
    value->setAccessibleName(propertyName->text());
    value->clear();
    value->lineEdit()->setReadOnly(led);
    value->lineEdit()->setPlaceholderText(mixed ? "Mixed" : led ? QString() : q.presets.first());
    if (led) {
        value->addItems({"Red", "Green", "Blue", "Amber", "White"});
        value->setCurrentIndex(mixed ? -1 : value->findText(formatted(component)));
        value->setToolTip("Choose the LED color");
    } else {
        value->addItems(q.presets);
        value->setCurrentIndex(mixed ? -1 : value->findText(formatted(component)));
        value->setEditText(mixed ? QString() : formatted(component));
        value->setToolTip("Type a value or select a preset. Units: " + q.units.join(", "));
    }
    previewValue();
}

void Circuit::previewValue() {
    auto edit = static_cast<ValueEdit *>(value->lineEdit());
    const auto q = quantity(commonKind());
    if (q.key.isEmpty() || edit->isReadOnly()) {
        edit->setHints({}, {});
        return;
    }
    const auto hints = valueHints(q, value->currentText());
    edit->setHints(hints.first, hints.second);
}

void Circuit::changeValue() {
    const auto kind = commonKind();
    if (kind.isEmpty() || active() || board->moving)
        return;
    const auto component = board->components.value(*board->selection.cbegin()).toObject();
    if (value->currentText().isEmpty() && board->selection.size() > 1)
        return;
    const auto q = quantity(kind);
    if (kind != "LED" && q.key.isEmpty())
        return;
    if (kind != "LED" && value->currentText().isEmpty() && component["value"].isNull())
        return;
    const auto property = componentProperty(kind, value->currentText());
    if (!property) {
        showProperties();
        message->setText(invalidValue(kind, q));
        return;
    }
    if (std::all_of(board->selection.cbegin(), board->selection.cend(), [&](const QString &id) {
            return board->components.value(id).toObject()["value"].toObject() == *property;
        })) {
        if (value->currentText() != formatted(component))
            value->setEditText(formatted(component));
        return;
    }
    applyValue(board->selection, kind, *property);
    showProperties();
}

void Circuit::commitProperty() {
    if (captionEdit && captionEdit->isVisible())
        commitCaption();
    if (value->hasFocus() || value->lineEdit()->hasFocus())
        changeValue();
}
void Circuit::editCaption(const QString &id, bool valuePart) {
    if (active() || board->moving || id == "uno")
        return;
    const auto shape = board->shapes.constFind(id);
    if (shape == board->shapes.cend())
        return;
    const auto component = board->components.value(id).toObject();
    const auto kind = component["kind"].toString();
    if (valuePart && kind != "LED" && quantity(kind).key.isEmpty())
        return;
    const auto box = valuePart ? shape->valueBox : shape->idBox;
    if (box.isEmpty())
        return;
    board->selected.clear();
    board->selection = {id};
    board->selectionChanged();
    captionId = id;
    captionValue = valuePart;
    captionEdit->setAccessibleName(valuePart ? "Part value" : "Part name");
    const double scale = board->transform().m11();
    QFont font = board->font();
    font.setPixelSize(std::clamp(qRound(14 * scale), 11, 20));
    captionEdit->setFont(font);
    const QRectF area = board->transform().mapRect(box);
    const double width =
        std::min(std::max(valuePart ? 96. : 64., area.width() + 16), std::max(64., board->width() - 4.));
    const double height = std::min(std::max(24., area.height() + 8), std::max(24., board->height() - 4.));
    QRectF field(area.center().x() - width / 2, area.center().y() - height / 2, width, height);
    field.moveLeft(std::clamp(field.left(), 2., std::max(2., board->width() - width - 2.)));
    field.moveTop(std::clamp(field.top(), 2., std::max(2., board->height() - height - 2.)));
    captionEdit->setGeometry(field.toRect());
    captionEdit->setText(valuePart ? formatted(component) : id);
    captionEdit->selectAll();
    captionEdit->show();
    captionEdit->setFocus();
    board->hint("Enter to apply · Esc to cancel");
}
void Circuit::commitCaption() {
    if (!captionEdit->isVisible() || captionClosing)
        return;
    const auto id = captionId;
    const bool valuePart = captionValue;
    const auto text = captionEdit->text();
    const bool focused = captionEdit->hasFocus();
    captionClosing = true;
    captionEdit->hide();
    static_cast<ValueEdit *>(captionEdit)->setHints({}, {});
    captionClosing = false;
    if (focused)
        board->setFocus();
    if (valuePart ? setValue(id, text) : renamePart(id, text.trimmed()))
        board->hint({});
}
void Circuit::cancelCaption() {
    if (!captionEdit->isVisible())
        return;
    const bool focused = captionEdit->hasFocus();
    captionClosing = true;
    captionEdit->hide();
    static_cast<ValueEdit *>(captionEdit)->setHints({}, {});
    captionClosing = false;
    if (focused)
        board->setFocus();
    board->hint({});
}
bool Circuit::setValue(const QString &id, const QString &text) {
    if (active() || board->moving || !board->components.contains(id))
        return false;
    const auto component = board->components.value(id).toObject();
    const auto kind = component["kind"].toString();
    const auto q = quantity(kind);
    if (kind != "LED" && q.key.isEmpty())
        return false;
    const auto property = componentProperty(kind, text);
    if (!property) {
        message->setText(invalidValue(kind, q));
        return false;
    }
    if (component["value"].toObject() == *property)
        return true;
    applyValue({id}, kind, *property);
    return true;
}
void Circuit::applyValue(const QSet<QString> &ids, const QString &kind, const QJsonObject &property) {
    auto next = graph();
    auto parts = next["parts"].toObject();
    auto properties = next.value("properties").toObject();
    for (const auto &id : ids) {
        parts[id] = kind;
        properties[id] = property;
    }
    next["parts"] = parts;
    next["properties"] = properties;
    next["version"] = 2;
    apply(next, true);
}
bool Circuit::renamePart(const QString &from, const QString &to) {
    if (from == to)
        return true;
    auto next = graph();
    auto parts = next["parts"].toObject();
    if (!parts.contains(from))
        return false;
    const bool valid = !to.isEmpty() && to.size() <= 16 && std::all_of(to.cbegin(), to.cend(), [](QChar c) {
        return (c >= u'0' && c <= u'9') || (c >= u'A' && c <= u'Z') || (c >= u'a' && c <= u'z');
    });
    if (from == "uno" || to == "uno") {
        message->setText("The Uno keeps its fixed part name.");
        return false;
    }
    if (!valid || parts.contains(to)) {
        message->setText("Use 1–16 ASCII letters or digits and a name not already in use.");
        return false;
    }
    auto layout = next.value("layout").toObject();
    auto properties = next.value("properties").toObject();
    auto rotations = next.value("rotations").toObject();
    auto move = [&](QJsonObject &entries) {
        if (entries.contains(from)) {
            entries.insert(to, entries.value(from));
            entries.remove(from);
        }
    };
    move(layout);
    move(properties);
    move(rotations);
    parts.insert(to, parts.value(from));
    parts.remove(from);
    next["parts"] = parts;
    next["layout"] = layout;
    if (!properties.isEmpty())
        next["properties"] = properties;
    if (!rotations.isEmpty())
        next["rotations"] = rotations;
    auto wires = next["wires"].toArray();
    for (int i = 0; i < wires.size(); ++i) {
        auto pair = wires[i].toArray();
        for (int k = 0; k < pair.size(); ++k) {
            const auto pin = pair[k].toString();
            if (pin.section('.', 0, 0) == from)
                pair[k] = to + pin.mid(from.size());
        }
        wires[i] = pair;
    }
    next["wires"] = wires;
    next["version"] = 2;
    apply(next, true);
    if (!board->catalog.contains(to))
        return false;
    board->selection = {to};
    board->selectionChanged();
    return true;
}
void Circuit::cancelWire() {
    cancelPlacement();
    if (board->moving)
        board->load(description);
    board->selected.clear();
    board->hint({});
    board->update();
}
void Circuit::addPart(std::optional<QPointF> drop, int angle) {
    if (!palette->currentItem())
        return;
    auto next = graph();
    auto parts = next["parts"].toObject(), positions = next["layout"].toObject();
    const auto kind = palette->currentItem()->text();
    auto id = freshId(parts, kind);

    // Search outward in rows, keeping space for pin targets and wire stubs.
    QRectF slot;
    if (drop) {
        slot = QRectF(board->placed(*drop) - offset(kind), QSizeF(146, 78));
    } else {
        for (int i = 0; i < 144; ++i) {
            slot = QRectF(300 + (i % 2) * 240 + (i / 6 % 4) * 480, 24 + (i % 6 / 2) * 112 + (i / 24) * 336,
                          146, 78);
            slot.moveTopLeft(board->placed(slot.topLeft() + offset(kind)) - offset(kind));
            bool free = true;
            for (auto key : parts.keys()) {
                auto box = board->body(key);
                if (key == "uno")
                    box.setHeight(366);
                if (slot.adjusted(-32, -28, 32, 28).intersects(box)) {
                    free = false;
                    break;
                }
            }
            if (free)
                break;
        }
    }
    parts[id] = kind;
    QJsonObject properties = next.value("properties").toObject();
    if (kind == "Capacitor")
        properties[id] = QJsonObject{{"picofarads", 100000}};
    if (kind == "Inductor")
        properties[id] = QJsonObject{{"nanohenries", 10000}};
    if (kind == "Potentiometer")
        properties[id] = QJsonObject{{"ohms", 10000}};
    if (!properties.isEmpty())
        next["properties"] = properties;
    if (angle) {
        auto angles = next.value("rotations").toObject();
        angles[id] = angle;
        next["rotations"] = angles;
    }
    positions[id] = QJsonArray{slot.x(), slot.y()};
    next["version"] = 2;
    next["parts"] = parts;
    next["layout"] = positions;
    apply(next, true);
    if (!board->catalog.contains(id))
        return;
    instances->setCurrentIndex(instances->findData(id));
    if (!drop && !QRectF(board->rect()).contains(board->transform().mapRect(slot))) {
        board->pan += QRectF(board->rect()).center() - board->transform().map(slot.center());
        board->update();
    }
}
void Circuit::copyParts() {
    if (active() || board->moving || board->selection.isEmpty())
        return;
    copiedBounds.clear();
    for (const auto &id : std::as_const(board->selection))
        if (id != "uno")
            copiedBounds.insert(id, board->body(id));
    if (!copiedBounds.isEmpty())
        copiedCenter = board->shapes.value(copiedBounds.firstKey()).pose.map(QPointF()).toPoint();
    copied = copiedBounds.isEmpty() ? QJsonObject() : graph();
}
void Circuit::pasteParts() {
    if (active() || board->moving || copiedBounds.isEmpty())
        return;
    auto next = graph();
    QMap<QString, QString> names;
    auto parts = next["parts"].toObject();
    for (const auto &id : copiedBounds.keys()) {
        const auto kind = copied["parts"].toObject().value(id).toString();
        const auto fresh = freshId(parts, kind);
        names.insert(id, fresh);
        parts[fresh] = copied["parts"].toObject().value(id);
    }
    next["parts"] = parts;
    // Try nearby positions as a group. A cut can reuse its old location.
    // On a crowded board leave an offset selection the user can drag away.
    QList<QRectF> occupied;
    for (const auto &id : board->shapes.keys())
        occupied.append(board->body(id).adjusted(-12, -12, 12, 12));
    auto freeAt = [&](QPoint shift) {
        const auto layout = copied.value("layout").toObject();
        for (auto it = copiedBounds.cbegin(); it != copiedBounds.cend(); ++it) {
            const auto at = point(layout.value(it.key())) + shift;
            if (std::abs(at.x()) > 4096 || std::abs(at.y()) > 4096)
                return false;
            for (const auto &other : std::as_const(occupied))
                if (other.intersects(it.value().translated(shift)))
                    return false;
        }
        return true;
    };
    const QPoint align = board->placed(copiedCenter) - copiedCenter;
    QPoint shift = align;
    if (!freeAt(shift)) {
        shift = board->placed(copiedCenter + QPoint(36, 60)) - copiedCenter;
        const int step = board->freePlacement ? 24 : Board::spacing;
        for (int distance = step; distance <= 288; distance += step) {
            const QList<QPoint> candidates{
                {0, distance},        {distance, 0},         {0, -distance},        {-distance, 0},
                {distance, distance}, {-distance, distance}, {distance, -distance}, {-distance, -distance}};
            auto found = std::find_if(candidates.cbegin(), candidates.cend(),
                                      [&](QPoint d) { return freeAt(align + d); });
            if (found != candidates.cend()) {
                shift = align + *found;
                break;
            }
        }
    }
    for (auto key : {"layout", "properties", "rotations"}) {
        const auto source = copied.value(key).toObject();
        auto entries = next.value(key).toObject();
        for (auto it = names.cbegin(); it != names.cend(); ++it) {
            if (!source.contains(it.key()))
                continue;
            auto entry = source.value(it.key());
            if (key == QLatin1String("layout")) {
                auto at = point(entry).toPoint() + shift;
                entry = QJsonArray{at.x(), at.y()};
            }
            entries[it.value()] = entry;
        }
        if (!entries.isEmpty())
            next[key] = entries;
    }
    auto wires = next["wires"].toArray();
    for (const auto &wire : copied["wires"].toArray()) {
        QJsonArray pair;
        for (const auto &terminal : wire.toArray()) {
            const auto name = terminal.toString();
            const auto id = name.section('.', 0, 0);
            if (names.contains(id))
                pair.append(names.value(id) + name.mid(id.size()));
        }
        if (pair.size() == 2)
            wires.append(pair);
    }
    next["wires"] = wires;
    next["version"] = 2;
    apply(next, true);
    if (board->catalog.contains(names.first())) {
        board->selection.clear();
        QRectF bounds;
        for (const auto &id : std::as_const(names)) {
            board->selection.insert(id);
            bounds = bounds.united(board->body(id));
        }
        if (!QRectF(board->rect()).contains(board->transform().mapRect(bounds)))
            board->pan += QRectF(board->rect()).center() - board->transform().map(bounds.center());
        board->selectionChanged();
    }
}
void Circuit::removePart() {
    auto ids = board->selection;
    ids.remove("uno");
    if (ids.isEmpty() || active() || board->moving)
        return;
    auto next = graph();
    for (auto key : {"parts", "layout", "properties", "rotations"}) {
        auto entries = next[key].toObject();
        for (const auto &id : ids)
            entries.remove(id);
        if (entries.isEmpty())
            next.remove(key);
        else
            next[key] = entries;
    }
    QJsonArray kept;
    for (auto item : next["wires"].toArray()) {
        auto pair = item.toArray();
        if (!ids.contains(pair[0].toString().section('.', 0, 0)) &&
            !ids.contains(pair[1].toString().section('.', 0, 0)))
            kept.append(item);
    }
    next["version"] = 2;
    next["wires"] = kept;
    apply(next, true);
}
void Circuit::load(const QJsonObject &value) {
    freeMode->setChecked(false);
    board->selection.clear();
    history.clear();
    description = {};
    apply(value, false);
    board->resetView();
}
void Circuit::apply(QJsonObject next, bool remember) {
    if (captionEdit && captionEdit->isVisible() && !captionClosing)
        cancelCaption();
    if (active())
        return;
    const auto data = wiring(QJsonDocument(next).toJson(QJsonDocument::Compact));
    if (data.contains("error")) {
        message->setText(data["error"].toString());
        return;
    }
    bool initial = description.isEmpty();
    if (remember && next != graph()) {
        if (history.size() == 64)
            history.removeFirst();
        history.append(graph());
    }
    bool different = graph() != data["graph"].toObject();
    description = data;
    board->load(data);
    if (palette->count() == 0) {
        for (auto value : data["palette"].toArray()) {
            const auto kind = value.toString();
            new QListWidgetItem(symbolIcon(kind), kind, palette);
        }
        palette->setCurrentRow(0);
    }
    {
        const QSignalBlocker blocked(instances);
        instances->clear();
        for (const auto &id : board->components.keys())
            instances->addItem(id + " · " + board->components.value(id).toObject()["kind"].toString(), id);
    }
    showProperties();
    undo->setEnabled(!history.empty());
    if (different)
        ++revision;
    board->hint({});
    if (different) {
        measure({});
        if (!initial)
            changed();
    }
}
QString Circuit::pinModes(const QJsonObject &data) {
    if (!data["ready"].toBool())
        return data["issue"].toString();
    if (data["graph"]["version"] == 1)
        return "sw D2 INPUT · led D13 OUTPUT";
    const auto plan = data["interactive"].toObject();
    const auto inputs = plan["inputs"].toObject(), outputs = plan["outputs"].toObject();
    QStringList pins;
    for (auto it = inputs.begin(); it != inputs.end(); ++it) {
        const auto input = it.value().toObject();
        pins << QString("%1 D%2 %3")
                    .arg(it.key())
                    .arg(input["pin"].toInt())
                    .arg(input["pull"].toBool() ? "INPUT" : "INPUT_PULLUP");
    }
    for (auto it = outputs.begin(); it != outputs.end(); ++it)
        pins << QString("%1 D%2 OUTPUT").arg(it.key()).arg(it.value().toInt());
    return pins.join(" · ");
}

QString Circuit::agentContext() const {
    // Reuse the validated editor snapshot. No routing, disk reads or simulation.
    QJsonObject facts;
    for (auto key : {"graph", "nets", "components", "interactive", "issue", "ready", "connectivity_sha256"})
        if (description.contains(key))
            facts.insert(key, description.value(key));
    const auto pins = description.value("pins").toObject();
    facts["unoPins"] = pins.value("uno");
    if (description.contains("library"))
        facts["library"] = description.value("library");
    else
        facts["kitPins"] = pins;
    QSet<QString> connected;
    for (const auto &net : description.value("nets").toArray())
        for (const auto &pin : net.toArray())
            connected.insert(pin.toString());
    QJsonArray missing;
    for (auto it = pins.begin(); it != pins.end(); ++it) {
        if (it.key() == "uno")
            continue;
        for (const auto &label : it.value().toArray()) {
            auto pin = it.key() + "." + label.toString();
            if (!connected.contains(pin))
                missing.append(pin);
        }
    }
    facts["unwired"] = missing;
    auto selected = board->selection.values();
    selected.sort();
    facts["selectedParts"] = QJsonArray::fromStringList(selected);
    if (!board->selected.isEmpty())
        facts["selectedPin"] = board->selected;
    return QString("Editor graph · revision %1 · static only\nSimulation pin plan · %2\n")
               .arg(revision)
               .arg(pinModes(description)) +
           QString::fromUtf8(QJsonDocument(facts).toJson(QJsonDocument::Compact));
}

void Circuit::showChangeList(const QJsonObject &design, bool sketch) {
    changeList = new QTextEdit;
    changeList->setReadOnly(true);
    changeList->setAccessibleName("Proposed circuit changes");
    changeList->setStyleSheet("QTextEdit { border: none; }");
    changeList->document()->setDocumentMargin(16);
    auto cursor = changeList->textCursor();
    auto line = [&](const QString &text, const QColor &color, bool heading = false) {
        QTextBlockFormat block;
        block.setTopMargin(heading && cursor.position() ? 18 : 4);
        if (cursor.position())
            cursor.insertBlock(block);
        QTextCharFormat style;
        style.setForeground(color);
        if (heading)
            style.setFontWeight(QFont::DemiBold);
        cursor.insertText(text, style);
    };
    const QColor normal("#e0e1e3"), muted("#adb2ba");
    if (comparison) {
        auto parts = [&](QString title, const QSet<QString> &ids, const QColor &color) {
            if (ids.isEmpty())
                return;
            line(title, color, true);
            auto sorted = ids.values();
            sorted.sort();
            for (const auto &id : sorted) {
                const auto old = board->components.value(id).toObject();
                const auto next = comparison->components.value(id).toObject();
                const auto component = next.isEmpty() ? old : next;
                QStringList details;
                if (next.isEmpty() || old.isEmpty()) {
                    const auto value = formatted(component);
                    if (!value.isEmpty())
                        details << value;
                } else {
                    if (formatted(old) != formatted(next))
                        details << formatted(old) + " → " + formatted(next);
                    if (board->angleOf(id) != comparison->angleOf(id))
                        details << QString("%1° → %2°").arg(board->angleOf(id)).arg(comparison->angleOf(id));
                    if (board->graph.value("layout")[id] != comparison->graph.value("layout")[id])
                        details << "moved";
                    if (details.isEmpty())
                        details << "wiring";
                }
                line(id + "  ·  " + component["kind"].toString() +
                         (details.isEmpty() ? "" : "  ·  " + details.join(", ")),
                     normal);
            }
        };
        parts("Added", comparison->added, "#56e09e");
        parts("Changed", comparison->modified, "#68b4ff");
        parts("Removed", comparison->removed, "#ff8e97");
        if (!comparison->addedWires.isEmpty() || !comparison->removedWires.isEmpty()) {
            line("Connections", normal, true);
            auto wires = [&](const Board *side, const QSet<int> &indices, QString sign, const QColor &color) {
                const auto pairs = side->graph["wires"].toArray();
                for (int i = 0; i < pairs.size(); ++i) {
                    if (!indices.contains(i))
                        continue;
                    const auto pair = pairs[i].toArray();
                    line(sign + pair[0].toString() + " ↔ " + pair[1].toString(), color);
                }
            };
            wires(board, comparison->removedWires, "−  ", "#ff8e97");
            wires(comparison, comparison->addedWires, "+  ", "#56e09e");
        }
        line(design["ready"].toBool() ? "Simulation pin plan" : "Check wiring", normal, true);
        line(pinModes(design), muted);
    }
    if (sketch) {
        line("Sketch included", normal, true);
        line("Accept applies the source edit too. Undo code and wiring separately after accepting.", muted);
    }
    changeList->moveCursor(QTextCursor::Start);
    partsPane->layout()->addWidget(changeList);
    library->hide();
    changeList->show();
}

void Circuit::reviewProposal(const QJsonObject &design, QPlainTextEdit *diff, bool sketch,
                             std::function<void(bool)> decide) {
    cancelWire();
    library->setEnabled(false);
    editorPane->hide();
    reviewPane = new QWidget(this);
    layout()->addWidget(reviewPane);
    auto pane = new QVBoxLayout(reviewPane);
    pane->setContentsMargins(0, 0, 0, 0);
    pane->setSpacing(0);
    auto row = [&] {
        auto bar = new QHBoxLayout;
        bar->setContentsMargins(10, 6, 10, 6);
        bar->setSpacing(4);
        pane->addLayout(bar);
        return bar;
    };
    auto button = [](QHBoxLayout *bar, const QString &text, const QString &name = "flat") {
        auto control = new QPushButton(text);
        control->setFocusPolicy(Qt::TabFocus);
        control->setObjectName(name);
        bar->addWidget(control);
        return control;
    };
    if (!design.isEmpty()) {
        auto modes = row();
        auto group = new QButtonGroup(reviewPane);
        comparison = new Board(reviewPane);
        comparison->showProposal(*board, design);
        comparison->setCursor(Qt::OpenHandCursor);
        comparison->setAccessibleDescription("Drag to pan · Scroll to zoom");
        auto mode = [&](const QString &name, Board::View view) {
            auto tab = button(modes, name);
            tab->setCheckable(true);
            group->addButton(tab);
            connect(tab, &QPushButton::clicked, comparison, [this, diff, view] {
                comparison->view = view;
                diff->hide();
                comparison->show();
                comparison->update();
            });
            tab->setChecked(view == Board::View::Changes);
        };
        mode("Before", Board::View::Before);
        mode("Changes", Board::View::Changes);
        mode("After", Board::View::After);
        auto details = button(modes, sketch ? "Diff + sketch" : "Diff");
        details->setCheckable(true);
        group->addButton(details);
        connect(details, &QPushButton::clicked, comparison, [this, diff] {
            comparison->hide();
            diff->show();
        });
        modes->addStretch();
        auto fit = button(modes, "Fit");
        connect(fit, &QPushButton::clicked, comparison, &Board::resetView);
        connect(details, &QPushButton::toggled, fit, &QPushButton::setDisabled);
        pane->addWidget(comparison, 1);
        diff->hide();
        auto legend = row();
        legend->addStretch();
        auto count = [&](const QString &name, const QColor &color, int n) {
            auto label = new QLabel(QString("%1 %2").arg(n).arg(name));
            label->setStyleSheet("color: " + color.name() + "; padding: 0 5px;");
            legend->addWidget(label);
        };
        count("added", "#56e09e", comparison->added.size());
        count("changed", "#68b4ff", comparison->modified.size());
        count("removed", "#ff8e97", comparison->removed.size());
        legend->addStretch();
    }
    pane->addWidget(diff, 1);
    auto actions = row();
    auto label = new QLabel(sketch ? (design.isEmpty() ? "Sketch edit" : "Wiring + sketch") : "Wiring edit");
    label->setWordWrap(true);
    label->setObjectName("result");
    actions->addWidget(label, 1);
    decline = button(actions, "Undo");
    decline->setToolTip("Discard this proposal and keep your original work");
    auto accept = button(actions, "Accept", "primary");
    accept->setToolTip("Apply the changes to the editor without saving");
    connect(decline, &QPushButton::clicked, reviewPane, [decide] { decide(false); });
    connect(accept, &QPushButton::clicked, reviewPane, [decide] { decide(true); });
    showChangeList(design, sketch);
    reviewPane->show();
    if (reviewChanged)
        reviewChanged(true);
}

void Circuit::endReview() {
    if (!reviewing())
        return;
    reviewPane->hide();
    reviewPane->deleteLater();
    reviewPane = nullptr;
    comparison = nullptr;
    decline = nullptr;
    changeList->hide();
    changeList->deleteLater();
    changeList = nullptr;
    library->show();
    editorPane->show();
    if (reviewChanged)
        reviewChanged(false);
    library->setEnabled(!active());
    if (isVisible() && window()->isActiveWindow())
        board->setFocus();
}

bool Circuit::acceptProposal(quint64 base, const QJsonObject &next) {
    if (active() || base != revision || next.isEmpty() || next == graph())
        return false;
    cancelWire();
    apply(next, true);
    return graph() == next;
}

void Circuit::measure(const QJsonObject &data) {
    result = data;
    slider->setEnabled(graph()["version"].toInt() == 1 && !result.isEmpty() &&
                       result["omitted"].toInt() == 0 && !result["truncated"].toBool() &&
                       result["verdict"].toString() != "inconclusive");
    slider->setVisible(slider->isEnabled());
    time->setVisible(slider->isEnabled());
    slider->setValue(750);
    scrub();
}
void Circuit::scrub() {
    if (!slider->isEnabled()) {
        board->indicate({}, {});
        return;
    }
    auto t = slider->value() * 16000;
    bool down = false;
    std::optional<bool> lamp;
    for (auto v : result["input_changes"].toArray()) {
        auto row = v.toArray();
        if (row[0].toInt() <= t)
            down = !row[1].toBool();
    }
    for (auto v : result["events"].toArray()) {
        auto row = v.toObject();
        if (row["cycle"].toInt() <= t)
            lamp = row["output"].toBool() ? std::optional<bool>(row["high"].toBool()) : std::nullopt;
    }
    time->setText(QString("%1 ms   ·   %2   ·   LED %3 (qualitative)")
                      .arg(slider->value())
                      .arg(down ? "Pressed" : "Released")
                      .arg(lamp ? (*lamp ? "on" : "off") : "unknown"));
    board->indicate(down, lamp);
}

void Circuit::beginPanel() {
    cancelCaption();
    cancelWire();
    board->panel = description.value("interactive").toObject();
    board->closed = board->held = board->lit = 0;
    pause->setChecked(false);
    pause->setText("Pause");
    pause->show();
    restart->show();
    library->setEnabled(false);
    freeMode->setEnabled(false);
    rotate->setEnabled(false);
    undo->setEnabled(false);
    clear->setEnabled(false);
}
void Circuit::endPanel() {
    board->panel = {};
    board->closed = board->held = board->lit = 0;
    pause->hide();
    restart->hide();
    library->setEnabled(true);
    freeMode->setEnabled(true);
    showProperties();
    undo->setEnabled(!history.empty());
    clear->setEnabled(true);
    board->indicate({}, {});
    board->hint({});
}
void Circuit::sample(quint32 state) {
    const quint16 lit = state & (state >> 16);
    if (board->lit != lit) {
        board->lit = lit;
        board->update();
    }
    QStringList levels;
    auto inputs = board->panel.value("inputs").toObject();
    auto outputs = board->panel.value("outputs").toObject();
    for (auto id : inputs.keys()) {
        int pin = inputs[id].toObject()["pin"].toInt();
        levels << QString("%1 D%2 %3").arg(id).arg(pin).arg(state & (1u << pin) ? "HIGH" : "LOW");
    }
    for (auto id : outputs.keys()) {
        int pin = outputs[id].toInt();
        levels << QString("%1 D%2 %3")
                      .arg(id)
                      .arg(pin)
                      .arg(!(state & (1u << (pin + 16))) ? "undriven"
                           : state & (1u << pin)         ? "HIGH"
                                                         : "LOW");
    }
    message->setText(levels.join("   ·   ") + "\nLEDs qualitative · Shift-click to hold or release buttons");
}
