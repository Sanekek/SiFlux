#pragma once
#include "routing.h"
#include <QComboBox>
#include <QJsonObject>
#include <QLabel>
#include <QLineEdit>
#include <QListWidget>
#include <QMap>
#include <QPushButton>
#include <QSet>
#include <QSlider>
#include <functional>
#include <optional>

class QPlainTextEdit;
class QTextEdit;
struct Control;
QJsonObject invoke(Control *control, const QByteArray &bytes);
QJsonObject localRequest(const QByteArray &bytes);
QJsonObject wiring(const QByteArray &bytes);
QJsonObject proposeWiring(const QJsonObject &graph, const QByteArray &reply, bool freePlacement = false);

class Board : public QWidget {
    friend class Circuit;
    friend struct Workflow;
    friend struct Benchmark;
    QJsonObject graph, catalog, components;
    QJsonObject panel;
    quint16 closed = 0, held = 0, lit = 0;
    bool illuminated(const QString &id) const;
    QString previewKind;
    int previewAngle = 0;
    QPointF previewPoint;
    static constexpr int spacing = 20;
    bool freePlacement = false;
    QPoint placed(QPointF center) const;
    QPointF dragCenter;
    // Review uses the untouched editor for the original shapes and routes.
    const Board *before = nullptr;
    enum class View { Before, Changes, After };
    View view = View::Changes;
    QSet<QString> added, removed, modified;
    QSet<int> addedWires, removedWires;
    QRectF overview;
    QPointF pan, start, delta;
    QSet<QString> selection, boxBase;
    QRectF marquee;
    QJsonObject dragAngles;
    Qt::MouseButton panButton = Qt::NoButton;
    bool spaceHeld = false, collapse = false;
    int angleOf(const QString &id) const;
    void previewDrag();
    QString selected, dragging, hovered;
    QPointF pointer;
    static constexpr double defaultZoom = 0.78;
    static constexpr double maxScale = 2.5;
    double fitScale() const;
    double zoom = defaultZoom;
    bool moving = false;
    std::optional<bool> light, pressed;

    struct Shape {
        QTransform pose;
        QRectF bounds, captionBox, idBox, valueBox;
        QString caption;
        QMap<QString, Routing::Port> ports;
    };
    QMap<QString, Shape> shapes;
    QList<QPolygonF> routes, beforeDrag;
    QMultiMap<QString, QPointF> branches;
    void arrange(const QString &id, QPointF origin);
    void markBranches();
    void routeWires(bool preview = false);
    QRectF body(const QString &id) const;
    QPointF pin(const QString &name) const;
    QString pinAt(QPointF pos) const;
    static void drawGrid(QPainter &p);
    void draw(QPainter &, const Board *diff = nullptr) const;
    void drawParts(QPainter &, const QSet<QString> &connected, const Board *diff, bool ghosts) const;
    void showProposal(const Board &original, const QJsonObject &data);
    void keyPressEvent(QKeyEvent *) override;
    void keyReleaseEvent(QKeyEvent *) override;
    void focusOutEvent(QFocusEvent *) override;
    void leaveEvent(QEvent *) override;
    void paintEvent(QPaintEvent *) override;
    void mousePressEvent(QMouseEvent *) override;
    void mouseMoveEvent(QMouseEvent *) override;
    void mouseReleaseEvent(QMouseEvent *) override;
    void mouseDoubleClickEvent(QMouseEvent *) override;
    void wheelEvent(QWheelEvent *) override;

  public:
    explicit Board(QWidget *parent);
    QTransform transform() const;
    void preview(const QString &kind, QPointF at, int angle);
    std::function<void(QJsonObject)> edit;
    std::function<void(QString)> hint;
    std::function<void(const QString &, bool)> labelEdit;
    std::function<void()> selectionChanged;
    std::function<void(QPointF, int)> place;
    void load(const QJsonObject &data);
    void resetView();
    void indicate(std::optional<bool> input, std::optional<bool> output);
};

class Circuit : public QWidget {
    friend struct Workflow;
    friend struct Benchmark;
    Board *board;
    QWidget *editorPane, *reviewPane = nullptr;
    Board *comparison = nullptr;
    QPushButton *decline = nullptr;
    QLabel *message, *time;
    QPushButton *undo, *remove, *clear, *rotate, *freeMode;
    QWidget *partsPane, *library;
    QTextEdit *changeList = nullptr;
    void showChangeList(const QJsonObject &design, bool sketch);
    QListWidget *palette;
    std::function<void()> cancelPlacement;
    QComboBox *instances, *value;
    QLabel *propertyName;
    void addPart(std::optional<QPointF> drop = {}, int angle = 0);
    void showProperties();
    void previewValue();
    void changeValue();
    QLineEdit *captionEdit = nullptr;
    QString captionId;
    bool captionValue = false, captionClosing = false;
    void editCaption(const QString &id, bool valuePart);
    void commitCaption();
    void cancelCaption();
    bool setValue(const QString &id, const QString &text);
    bool renamePart(const QString &from, const QString &to);
    void applyValue(const QSet<QString> &ids, const QString &kind, const QJsonObject &property);
    void buildLibrary();
    void removePart();
    void copyParts();
    void pasteParts();
    QJsonObject copied;
    QMap<QString, QRectF> copiedBounds;
    QPoint copiedCenter;
    QString commonKind() const;
    QSlider *slider;
    QJsonObject description, result;
    quint64 revision = 0;
    QList<QJsonObject> history;
    void apply(QJsonObject next, bool remember);
    void scrub();

  public:
    Circuit();
    QPushButton *pause, *restart;
    bool active() const { return !board->panel.isEmpty(); }
    quint16 command() const { return board->closed | (pause->isChecked() << 1); }
    void beginPanel();
    void endPanel();
    void sample(quint32 state);
    QWidget *partsPanel() const { return partsPane; }
    void load(const QJsonObject &graph);
    QJsonObject graph() const { return description.value("graph").toObject(); }
    QString issue() const { return description.value("issue").toString(); }
    quint64 graphRevision() const { return revision; }
    static QString pinModes(const QJsonObject &data);
    QString agentContext() const;
    bool reviewing() const { return reviewPane != nullptr; }
    bool freePlacement() const { return freeMode->isChecked(); }
    void reviewProposal(const QJsonObject &design, QPlainTextEdit *diff, bool sketch,
                        std::function<void(bool)> decide);
    void endReview();
    bool acceptProposal(quint64 base, const QJsonObject &next);
    void measure(const QJsonObject &data);
    void cancelWire();
    void commitProperty();
    std::function<void()> showLibrary;
    std::function<void()> changed, contextChanged;
    std::function<void(bool)> reviewChanged;
};
