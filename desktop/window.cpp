#include "window.h"
#include "codex.h"
#include <QApplication>
#include <QBoxLayout>
#include <QClipboard>
#include <QCloseEvent>
#include <QCryptographicHash>
#include <QFileDialog>
#include <QFileInfo>
#include <QHelpEvent>
#include <QInputDialog>
#include <QJsonArray>
#include <QJsonDocument>
#include <QMenu>
#include <QMenuBar>
#include <QMessageBox>
#include <QMouseEvent>
#include <QPainter>
#include <QScrollArea>
#include <QShortcut>
#include <QSignalBlocker>
#include <QSplitter>
#include <QTabBar>
#include <QTextBlock>
#include <QTextDocument>
#include <QToolButton>
#include <QToolTip>
#include <QtConcurrent/QtConcurrentRun>

// The GUI owns the control until the future completes. No Rust or Qt objects
// cross this boundary by value. The worker borrows one immutable UTF-8 array.
extern "C" {
Control *lab_control();
quint32 lab_panel(const Control *, quint16);
quint64 lab_uart(const Control *, quint64, char *);
void lab_cancel(const Control *);
void lab_release(Control *);
char *lab_run(const Control *, const char *, size_t);
void lab_free(char *);
}
QJsonObject invoke(Control *control, const QByteArray &bytes) {
    char *reply = lab_run(control, bytes.constData(), size_t(bytes.size()));
    const auto parsed = QJsonDocument::fromJson(reply).object();
    lab_free(reply);
    return parsed;
}
QJsonObject localRequest(const QByteArray &bytes) {
    auto handle = lab_control();
    auto reply = invoke(handle, bytes);
    lab_release(handle);
    return reply;
}
QJsonObject wiring(const QByteArray &bytes) {
    return localRequest("wiring:" + bytes);
}
QJsonObject proposeWiring(const QJsonObject &graph, const QByteArray &reply, bool freePlacement) {
    // Preserve the original response for strict Rust parsing, including duplicate keys.
    return localRequest(QByteArray(freePlacement ? "proposal:[true," : "proposal:[false,") +
                        QJsonDocument(graph).toJson(QJsonDocument::Compact) + "," + reply + "]");
}
namespace {
QJsonObject emptyWiring() {
    return QJsonObject{{"version", 2},
                       {"parts", QJsonObject{{"uno", "Uno Rev3"}}},
                       {"layout", QJsonObject{{"uno", QJsonArray{61, 37}}}},
                       {"wires", QJsonArray{}}};
}
QLabel *label(const QString &text, const char *name) {
    auto l = new QLabel(text);
    l->setObjectName(name);
    l->setTextFormat(Qt::PlainText);
    return l;
}
QIcon glyph(std::initializer_list<QPolygonF> strokes, bool filled = false) {
    QPixmap pixmap(32, 32);
    pixmap.setDevicePixelRatio(2);
    pixmap.fill(Qt::transparent);
    QPainter painter(&pixmap);
    painter.setRenderHint(QPainter::Antialiasing);
    painter.setPen(QPen(QColor("#d6d7da"), 1.3, Qt::SolidLine, Qt::RoundCap, Qt::RoundJoin));
    for (const auto &stroke : strokes) {
        if (filled) {
            painter.setPen(Qt::NoPen);
            painter.setBrush(QColor("#18191b"));
            painter.drawPolygon(stroke);
        } else
            painter.drawPolyline(stroke);
    }
    painter.end();
    return QIcon(pixmap);
}
// Qt clips its floating drag image at the tab bar edges. Move whole tabs
// between slots instead, leaving a single tab stationary.
class EditorTabBar final : public QTabBar {
    int dragged = -1;
    QPoint start;

    void mousePressEvent(QMouseEvent *event) override {
        start = event->position().toPoint();
        dragged = event->button() == Qt::LeftButton ? tabAt(start) : -1;
        QTabBar::mousePressEvent(event);
    }
    void mouseMoveEvent(QMouseEvent *event) override {
        if (dragged < 0 || dragged >= count() || !(event->buttons() & Qt::LeftButton))
            return QTabBar::mouseMoveEvent(event);
        const auto point = event->position().toPoint();
        if (count() < 2 || (point - start).manhattanLength() < QApplication::startDragDistance())
            return;
        const int target = tabAt(QPoint(point.x(), tabRect(dragged).center().y()));
        if (target < 0 || target == dragged)
            return;
        // Cross the neighbor's midpoint before swapping different-width tabs.
        if ((point.x() - tabRect(target).center().x()) * (target - dragged) < 0)
            return;
        moveTab(dragged, target);
        dragged = target;
        start = point;
    }
    void mouseReleaseEvent(QMouseEvent *event) override {
        dragged = -1;
        QTabBar::mouseReleaseEvent(event);
    }
};

class FileMenu final : public QMenu {
  public:
    using QMenu::QMenu;

    // Disabled actions may never become active. Hit-test the delayed help event directly.
    bool event(QEvent *event) override {
        if (event->type() != QEvent::ToolTip)
            return QMenu::event(event);
        const auto help = static_cast<QHelpEvent *>(event);
        const auto action = actionAt(help->pos());
        if (action && !action->isEnabled() && !action->isSeparator()) {
            QToolTip::showText(help->globalPos(), action->toolTip(), this, actionGeometry(action));
        } else {
            QToolTip::hideText();
            event->ignore();
        }
        return true;
    }
};

class FileTree final : public QTreeWidget {
  public:
    std::function<void()> openSelection;
    void keyPressEvent(QKeyEvent *event) override {
        if (event->key() == Qt::Key_Return || event->key() == Qt::Key_Enter)
            openSelection();
        else
            QTreeWidget::keyPressEvent(event);
    }
    bool opening = false;
    void mouseReleaseEvent(QMouseEvent *event) override {
        opening = event->button() == Qt::LeftButton &&
                  !(event->modifiers() & (Qt::ControlModifier | Qt::ShiftModifier));
        QTreeWidget::mouseReleaseEvent(event);
        opening = false;
    }
};

class SketchTitle final : public QLabel {
    void paintEvent(QPaintEvent *) override {
        QPainter painter(this);
        painter.setPen(palette().windowText().color());
        painter.drawText(rect(), Qt::AlignCenter, fontMetrics().elidedText(text(), Qt::ElideMiddle, width()));
    }
};

class EditorTabs final : public QTabWidget {
  public:
    EditorTabs() { setTabBar(new EditorTabBar); }
};

const char *theme = R"(
QWidget { background: #1a1b1d; color: #e0e1e3; font-family: monospace; font-size: 13px; }
QWidget#header { background: qlineargradient(x1:0,y1:0,x2:0,y2:1,stop:0 #292a2c,stop:1 #202123); border-bottom: 1px solid #424346; }
QLabel, QCheckBox { background: transparent; }
QMenuBar, QMenuBar::item { background: transparent; }
QMenuBar::item { padding: 7px 8px; border-radius: 3px; }
QMenuBar::item:selected { background: #383a3d; color: white; }
QMenuBar::item:pressed { background: #484a4e; }
QFrame#divider { background: #484a4e; border: none; }
QLabel#muted { color: #adafb4; font-size: 12px; }
QLabel#section { font-size: 13px; font-weight: bold; }
QLabel#result { font-size: 16px; font-weight: bold; }
QLabel#values { color: #dadbdd; padding: 10px 0; border-top: 1px solid #38393c; border-bottom: 1px solid #38393c; }
QPlainTextEdit { font-size: 15px; border: none; background: #131416; selection-background-color: #50545a; selection-color: white; }
QPlainTextEdit#output { background: #161719; font-size: 13px; padding: 12px; color: #c3c5c9; }
QPushButton, QComboBox, QLineEdit, QMenu { border: 1px solid #454649; border-radius: 3px; padding: 6px 10px; background: #292a2d; }
QPushButton#flat { border-color: transparent; background: transparent; padding: 5px 8px; }
QComboBox, QLineEdit { background: #151618; }
QLineEdit { padding: 4px 6px; placeholder-text-color: #9b9da3; }

QPushButton:hover, QPushButton#flat:hover, QComboBox:hover { background: #383a3d; border-color: #606266; }
QPushButton:pressed, QPushButton:checked, QPushButton#flat:checked { background: #343639; color: white; }
QPushButton:disabled, QComboBox:disabled { color: #909297; background: #212225; }
QPushButton#primary:enabled { background: qlineargradient(x1:0,y1:0,x2:0,y2:1,stop:0 #fafafa,stop:1 #c7c9cc); color: #151618; font-weight: bold; border-color: #efefef; }
QPushButton#primary:hover { background: white; }
QPushButton#primary:pressed { background: #babcc0; }
QPushButton:focus, QPushButton#flat:focus, QComboBox:focus, QLineEdit:focus { border: 1px solid #d8dadd; }
QPushButton#primary:focus { border: 2px solid #777b80; padding: 5px 9px; }
QMenu { padding: 4px; }
QMenu::item { padding: 7px 18px; }
QMenu::item:enabled:selected, QAbstractItemView::item:selected { background: #484a4e; color: white; }
QMenu::item:disabled { color: #85878d; background: transparent; }
QListWidget#parts { background: #151618; border: 1px solid #38393c; outline: none; }
QListWidget#parts:focus { border-color: #999da2; }
QListWidget#parts::item { padding: 4px 8px; border-left: 2px solid transparent; }
QListWidget#parts::item:hover { background: #242629; }
QListWidget#parts::item:selected { background: #303236; border-left-color: #e0e1e3; color: white; }
QTreeWidget#files, QWidget#filesViewport { background: #151618; border: none; outline: none; }
QTreeWidget#files { selection-background-color: #303236; selection-color: white; }
QTreeWidget#files::item { background: #151618; color: #c7c9cc; padding: 5px; }
QTreeWidget#files::item:hover { background: #242629; }
QTreeWidget#files::item:selected { background: #303236; color: white; }
QToolButton#closeEditor { background: transparent; border: none; border-radius: 3px; padding: 0; }
QToolButton#closeEditor:hover { background: #383a3d; }
QToolButton#closeEditor:pressed { background: #484a4e; }
QTabWidget::pane { border: none; }
QTabBar::tab { background: #1c1d20; color: #aeb0b5; padding: 10px 17px; border-right: 1px solid #333437; border-top: 2px solid transparent; }
QTabBar::tab:hover { background: #292a2d; }
QTabBar::tab:selected { color: white; background: #131416; border-top-color: #d6d8db; }
QSplitter::handle { background: #38393c; }
QSplitter::handle:hover { background: #85878c; }
QToolTip { color: #fafafa; background: #242528; border: 1px solid #55565a; }
)";
} // namespace

Window::Window(const QString &directory)
    : book(directory), settings(book.preferences(), QSettings::IniFormat) {
    setStyleSheet(theme);
    resize(1240, 800);
    auto root = new QWidget;
    setCentralWidget(root);
    auto column = new QVBoxLayout(root);
    column->setContentsMargins(0, 0, 0, 0);
    column->setSpacing(0);
    tabs = new EditorTabs;
    auto menus = toolbar();
    mainSplit = new QSplitter;
    column->addWidget(mainSplit, 1);
    contentSplit = new QSplitter(Qt::Vertical);
    tabs->setUsesScrollButtons(true);
    tabs->tabBar()->setSelectionBehaviorOnRemove(QTabBar::SelectPreviousTab);
    tabs->tabBar()->setContextMenuPolicy(Qt::CustomContextMenu);
    connect(tabs->tabBar(), &QWidget::customContextMenuRequested, this, [this](QPoint point) {
        auto bar = tabs->tabBar();
        const int index = bar->tabAt(point);
        if (index < 0)
            return;
        QMenu menu(this);
        auto close = menu.addAction("Close tab");
        auto others = menu.addAction("Close other tabs");
        others->setEnabled(tabs->count() > 1);
        auto all = menu.addAction("Close all tabs");
        auto choice = menu.exec(bar->mapToGlobal(point));
        if (choice == close)
            closeTab(index);
        else if (choice == others || choice == all)
            for (int i = tabs->count() - 1; i >= 0; --i)
                if (choice == all || i != index)
                    closeTab(i);
    });
    workspace = new QStackedWidget;
    workspace->addWidget(tabs);
    circuit = new Circuit;
    circuit->showLibrary = [this] { sidebar->setCurrentIndex(0); };
    circuit->changed = [this] {
        edited();
        if (selection->currentIndex() < 0)
            display();
    };
    workspace->addWidget(circuit);
    emptyEditor = new QPushButton("Open a project file    Ctrl+Shift+E");
    emptyEditor->setObjectName("flat");
    connect(emptyEditor, &QPushButton::clicked, this, &Window::showFiles);
    workspace->addWidget(emptyEditor);
    contentSplit->addWidget(workspace);
    output = new QTabWidget;
    contentSplit->addWidget(output);
    auto panel = new QWidget;
    auto pane = new QVBoxLayout(panel);
    pane->setContentsMargins(0, 0, 0, 0);
    logs = new QPlainTextEdit;
    logs->setObjectName("output");
    logs->setReadOnly(true);
    logs->setLineWrapMode(QPlainTextEdit::NoWrap);
    pane->addWidget(logs);
    jump = new QPushButton("Go to first diagnostic   F8");
    jump->hide();
    pane->addWidget(jump);
    connect(jump, &QPushButton::clicked, this, &Window::diagnostic);
    output->addTab(panel, "Build output");
    port = new QComboBox;
    port->setAccessibleName("Virtual port");
    port->addItems({"Virtual UART", "Disconnected"});
    port->setToolTip("Live simulation and replay · physical serial and upload disabled");
    connect(port, &QComboBox::currentIndexChanged, this, [this] { display(); });
    monitor = new Monitor(port);
    output->addTab(monitor, "Serial monitor");
    auto inspectorScroll = new QScrollArea;
    inspectorScroll->setFrameShape(QFrame::NoFrame);
    inspectorScroll->setWidgetResizable(true);
    inspectorScroll->setMinimumWidth(300);
    inspectorScroll->setWidget(inspector());
    sidebar = new QTabWidget;
    sidebar->addTab(circuit->partsPanel(), "Parts");
    sidebar->addTab(inspectorScroll, "Pin inspector");
    auto browser = new QWidget;
    auto filesLayout = new QVBoxLayout(browser);
    filesLayout->setContentsMargins(0, 0, 0, 0);
    filesLayout->setSpacing(0);
    auto browserTree = new FileTree;
    tree = browserTree;
    tree->setSelectionMode(QAbstractItemView::ExtendedSelection);
    tree->setObjectName("files");
    tree->viewport()->setObjectName("filesViewport");
    tree->setAccessibleName("Project files");
    tree->setHeaderHidden(true);
    tree->setIndentation(16);
    tree->setEditTriggers(QAbstractItemView::NoEditTriggers);
    filesLayout->addWidget(tree);
    auto createFile = new QPushButton("+ New file");
    createFile->setObjectName("flat");
    filesLayout->addWidget(createFile);
    connect(createFile, &QPushButton::clicked, this, &Window::addFile);
    connect(tree, &QTreeWidget::itemClicked, this, [this, browserTree](QTreeWidgetItem *item) {
        if (browserTree->opening && item->parent())
            openFiles({item->data(0, Qt::UserRole).toString()});
    });
    tree->setContextMenuPolicy(Qt::CustomContextMenu);
    connect(tree, &QWidget::customContextMenuRequested, this, &Window::fileMenu);
    auto treeKey = [this](QKeySequence key, auto action) {
        auto shortcut = new QShortcut(key, tree, action);
        shortcut->setContext(Qt::WidgetShortcut);
    };
    browserTree->openSelection = [this] {
        auto names = selectedFiles();
        auto current = tree->currentItem();
        if (names.isEmpty() && current && current->parent())
            names << current->data(0, Qt::UserRole).toString();
        openFiles(names);
    };
    treeKey(Qt::Key_F2, [this] {
        const auto names = selectedFiles();
        if (names.size() == 1)
            renameFile(names.first());
    });
    treeKey(Qt::Key_Delete, [this] { deleteFiles(selectedFiles()); });
    treeKey(QKeySequence::Copy, [this] {
        const auto names = selectedFiles();
        if (!names.isEmpty())
            QApplication::clipboard()->setText(names.join('\n'));
    });
    sidebar->addTab(browser, "Files");
    sidebar->setTabToolTip(2, "Project files · Ctrl+Shift+E");
    sidebar->setTabVisible(0, false);
    mainSplit->addWidget(sidebar);
    mainSplit->addWidget(contentSplit);
    agent = new CodexPanel(tabs);
    circuit->contextChanged = [this] { agent->refreshSource(); };
    circuit->reviewChanged = [this](bool reviewing) {
        sidebar->setTabText(0, reviewing ? "Changes" : "Parts");
        build->setEnabled(!reviewing && !control);
        run->setEnabled(!reviewing && !control && board->currentData() == "uno");
    };
    agent->canEditCircuit = [this] {
        return board->currentData() == "uno" && !control && !circuit->active();
    };
    agent->projectRevision = [this] {
        return book.directory(document).toUtf8() + ":" + document.revision + ":" +
               QByteArray::number(changeNumber) + ":" + targetId().toUtf8();
    };
    agent->projectFiles = [this] { return files; };
    agent->openInstructions = [this] {
        if (!files.contains(instructionsFile)) {
            files.insert(instructionsFile, defaultInstructions());
            rebuildTree();
            edited();
            agent->setInstructionsEnabled(true);
        }
        openFile(instructionsFile);
    };
    agent->editFile = [this](const QString &name) {
        openFile(name);
        return editor();
    };
    agent->prepareCanvas = [this] {
        circuit->load(emptyWiring());
        return circuit;
    };
    agent->finishNewCircuit = [this](bool accept) {
        if (accept)
            attachWiring();
        else {
            switchView->setChecked(false);
            switchView->hide();
        }
    };
    agent->showWiring = [this] {
        switchView->show();
        switchView->setChecked(true);
        sidebar->setCurrentIndex(0);
    };
    agent->cancelTool = [this] {
        if (control && agentJob)
            cancel->click();
    };
    agent->runTool = [this](const QString &action, int pin) -> QString {
        if (control || circuit->reviewing())
            return "Busy. Stop the current operation first.";
        if (qEnvironmentVariableIsEmpty("M1A_HOME"))
            return "Uno tools missing. Use Tools → Set up Uno tools.";
        status->setText("Run declined. No results shared.");
        start(action != "build", action == "sample" ? pin : -1, true);
        return control && agentJob ? QString() : status->text();
    };
    agent->saveSource = [this](const QString &name, const QString &text) -> QString {
        if (document.revision.isEmpty())
            return save() ? " · Saved project" : " · Unsaved, press Ctrl+S to save";
        if (!document.files.contains(name))
            return " · New file, press Ctrl+S to save";
        try {
            book.saveSource(document, name, text);
        } catch (const QString &error) {
            status->setText(error);
            return " · Unsaved. " + error;
        }
        const auto now = snapshot();
        syncTree();
        dirty = now.files != document.files || now.circuit != document.circuit;
        recovery.stop();
        locate();
        try {
            if (dirty)
                book.recover(now);
            else
                book.discard();
        } catch (const QString &error) {
            status->setText("Saved file, recovery update failed · " + error);
            return " · Saved, recovery update failed";
        }
        status->setText("Saved " + name);
        return " · Saved";
    };
    agent->evidence = [this] {
        CodexPanel::Evidence items;
        const auto now = snapshot();
        auto identity = [&](const QByteArray &input, bool simulation, int pin = -1) {
            const auto hash = QCryptographicHash::hash(input, QCryptographicHash::Sha256).toHex();
            return QString(input == now.request(simulation, pin) ? "Current" : "Previous") +
                   " snapshot · input SHA-256 " + QString::fromLatin1(hash) + "\n";
        };
        if (!control && !built.isEmpty()) {
            auto text = sampled.isEmpty() ? logs->toPlainText().toUtf8() : sampleBuild;
            if (text.size() > 8192)
                text = text.left(8192) + "\n[remaining diagnostics omitted]";
            items.append({"Build output", identity(built, simulated, samplePin) + QString::fromUtf8(text)});
        }
        QByteArray uart;
        QString serial;
        if (!control && !sampled.isEmpty()) {
            auto pins = sampled;
            for (auto byte : pins.take("uart").toArray())
                uart += char(byte.toInt());
            const auto id = identity(built, true, samplePin);
            items.append(
                {"Pin samples", id + QString::fromUtf8(QJsonDocument(pins).toJson(QJsonDocument::Compact))});
            serial = id + QString("Sampled · %1 bytes received").arg(sampled["uart_total"].toInteger());
        }
        if (sampled.isEmpty() && !last.isEmpty() && !measuredInput.isEmpty()) {
            auto data = last;
            for (auto byte : data.take("uart").toArray())
                uart += char(byte.toInt());
            auto events = data.take("events").toArray();
            if (events.size() > 32) {
                data["additional_events_omitted"] = events.size() - 32;
                while (events.size() > 32)
                    events.removeLast();
            }
            data["events"] = events;
            const auto id = identity(measuredInput, true);
            items.append({"Simulation result",
                          id + "Simulated GPIO · cycles, no bench evidence\n" +
                              QString::fromUtf8(QJsonDocument(data).toJson(QJsonDocument::Compact))});
            serial = id + "Captured";
        }
        if (!serialTail.isEmpty()) {
            uart = serialTail;
            serial = identity(built, true, samplePin) + serialState +
                     QString(" · %1 bytes received").arg(serialTotal);
        }
        if (!uart.isEmpty()) {
            const auto tail = uart.right(4096);
            items.append(
                {"Virtual serial",
                 serial +
                     QString(" · simavr UART0, last %1 bytes (UTF-8, firmware claims only)\n")
                         .arg(tail.size()) +
                     QString::fromUtf8(
                         QJsonDocument(QJsonArray{QString::fromUtf8(tail)}).toJson(QJsonDocument::Compact))});
        }
        return items;
    };
    auto updateContext = [this] { agent->setContext(targetName(), switchView->isChecked()); };
    auto changedTarget = [this, updateContext] {
        updateContext();
        jump->hide();
        const bool uno = board->currentData() == "uno";
        run->setEnabled(uno && !control && !circuit->reviewing());
        run->setToolTip(uno ? "Run Uno simulation · F5" : "Simulation requires Arduino Uno");
        if (!installing) {
            status->setText(board->currentData().toString().isEmpty()
                                ? "Select a build target"
                                : targetName() + (uno ? " · Build and simulate" : " · Build only (Ctrl+B)"));
            if (!last.isEmpty() && selection->count() > 0)
                selection->setItemText(selection->currentIndex(), "Previous snapshot");
        }
    };
    connect(board, &QComboBox::currentIndexChanged, this, changedTarget);
    connect(processor, &QComboBox::currentIndexChanged, this, changedTarget);
    connect(switchView, &QPushButton::toggled, this, updateContext);
    updateContext();
    mainSplit->addWidget(agent);
    mainSplit->setSizes({370, 520, 350});
    mainSplit->setStretchFactor(1, 1);
    contentSplit->setSizes({525, 165});
    contentSplit->setStretchFactor(0, 1);
    for (auto split : {contentSplit, mainSplit}) {
        split->setChildrenCollapsible(false);
        split->setHandleWidth(2);
    }
    auto bottom = new QHBoxLayout;
    status = label("Ready", "muted");
    status->setMinimumWidth(0);
    status->setSizePolicy(QSizePolicy::Ignored, QSizePolicy::Preferred);
    location = label("", "muted");
    bottom->setContentsMargins(8, 2, 8, 2);
    auto toggle = [&](const QString &name, QWidget *panel) {
        auto b = new QPushButton(name);
        b->setObjectName("flat");
        b->setCheckable(true);
        b->setChecked(true);
        connect(b, &QPushButton::toggled, panel, &QWidget::setVisible);
        bottom->addWidget(b);
        return b;
    };
    sidebarToggle = toggle("Side panel", sidebar);
    sidebarToggle->setToolTip("Show or hide the entire left panel");
    bottom->addSpacing(12);
    bottom->addWidget(switchView);
    bottom->addSpacing(12);
    bottom->addWidget(status, 1);
    bottom->addWidget(location);
    bottom->addSpacing(14);
    consoleToggle = toggle("Output", output);
    agentToggle = toggle("Codex", agent);
    agentToggle->setToolTip("Show or hide the Codex sidebar");
    agentToggle->setIcon(glyph({{{2, 2}, {14, 2}, {14, 14}, {2, 14}, {2, 2}}, {{10, 2}, {10, 14}}}));
    consoleToggle->setIcon(glyph({{{2, 2}, {14, 2}, {14, 14}, {2, 14}, {2, 2}}, {{2, 10}, {14, 10}}}));
    sidebarToggle->setIcon(glyph({{{2, 2}, {14, 2}, {14, 14}, {2, 14}, {2, 2}}, {{6, 2}, {6, 14}}}));
    column->addLayout(bottom);
    // Keep focus cues for keyboard navigation without retaining them after clicks.
    for (auto button : root->findChildren<QPushButton *>())
        button->setFocusPolicy(Qt::TabFocus);
    recovery.setSingleShot(true);
    recovery.setInterval(350);
    connect(&recovery, &QTimer::timeout, this, [this] {
        try {
            book.recover(snapshot());
        } catch (const QString &error) {
            status->setText("Recovery failed · " + error);
        }
    });
    connect(tabs, &QTabWidget::currentChanged, this, [this] {
        if (installing)
            return;
        if (!switchView->isChecked())
            workspace->setCurrentWidget(editor() ? static_cast<QWidget *>(tabs) : emptyEditor);
        syncTree();
        locate();
    });
    panelTimer.setInterval(25);
    connect(&panelTimer, &QTimer::timeout, this, [this] {
        if (!cancel->isEnabled())
            return;
        pollUart();
        const auto sample = lab_panel(control, circuit->active() ? circuit->command() : 0);
        if (!(sample & 1))
            return;
        if (!circuit->active()) {
            switchView->setChecked(true);
            output->setCurrentWidget(monitor);
            consoleToggle->setChecked(port->currentIndex() == 0 && monitor->received > 0);
            circuit->beginPanel();
            cancel->setText("Stop");
            logs->setPlainText("simavr 1.7 · live GPIO and UART0. No trace or electrical verdict.");
        }
        circuit->sample(sample);
        status->setText(circuit->pause->isChecked() ? "Paused" : "Running · simavr · Esc stops");
    });
    connect(circuit->restart, &QPushButton::clicked, this, [this] {
        restarting = true;
        cancel->click();
    });
    connect(&job, &QFutureWatcher<QJsonObject>::finished, this, &Window::finish);
    install(Sketch::blank("Untitled"));
    setupMenus(menus);
    // The first launch opens every pane. Later launches restore the last window,
    // divider sizes and pane visibility from the private sketchbook.
    auto restore = [&](const char *key, QPushButton *toggle) {
        if (settings.contains(key))
            toggle->setChecked(settings.value(key).toBool());
    };
    restore("sidebar/visible", sidebarToggle);
    restore("output/visible", consoleToggle);
    restore("agent/visible", agentToggle);
    agent->restorePreferences(settings);
    try {
        agent->restoreChats(book.chats());
    } catch (const QString &error) {
        chatsReadable = false;
        status->setText("Could not restore chats. " + error);
    }
    if (settings.contains("window/geometry"))
        restoreGeometry(settings.value("window/geometry").toByteArray());
    if (settings.contains("split/main"))
        mainSplit->restoreState(settings.value("split/main").toByteArray());
    if (settings.contains("split/content"))
        contentSplit->restoreState(settings.value("split/content").toByteArray());
}

void Window::setupMenus(QMenuBar *menus) {
    auto file = menus->addMenu("&File");
    auto editMenu = menus->addMenu("&Edit");
    auto view = menus->addMenu("&View");
    auto projectMenu = menus->addMenu("&Project");
    auto tools = menus->addMenu("&Tools");
    auto help = menus->addMenu("&Help");

    file->addAction("New sketch", QKeySequence::New, this, [this] { change(true); });
    file->addAction("New circuit", this, [this] { change(true, true); });
    file->addAction("Open…", QKeySequence::Open, this, [this] { change(false); });
    file->addSeparator();
    file->addAction("Save", QKeySequence::Save, this, [this] { save(); });
    file->addAction("Save as…", QKeySequence::SaveAs, this, [this] { save(true); });
    file->addSeparator();
    file->addAction("Close tab", QKeySequence("Ctrl+W"), this, [this] {
        if (workspace->currentWidget() == tabs && !agent->isAncestorOf(QApplication::focusWidget()))
            closeTab(tabs->currentIndex());
    });
    file->addAction("Quit", QKeySequence::Quit, this, &Window::close);

    // Leave standard editing shortcuts with the focused widget.
    auto sourceCommand = [this, editMenu](const QString &title, auto command) {
        return editMenu->addAction(title, this, [this, command] {
            if (auto source = editor()) {
                source->setFocus();
                (source->*command)();
            }
        });
    };
    auto undo = sourceCommand("Undo\tCtrl+Z", &Source::undo);
    auto redo = sourceCommand("Redo\tCtrl+Shift+Z", &Source::redo);
    editMenu->addSeparator();
    auto cut = sourceCommand("Cut\tCtrl+X", &Source::cut);
    auto copy = sourceCommand("Copy\tCtrl+C", &Source::copy);
    auto paste = sourceCommand("Paste\tCtrl+V", &Source::paste);
    auto select = sourceCommand("Select all\tCtrl+A", &Source::selectAll);
    connect(editMenu, &QMenu::aboutToShow, this, [this, undo, redo, cut, copy, paste, select] {
        auto source = switchView->isChecked() ? nullptr : editor();
        undo->setEnabled(source && source->document()->isUndoAvailable());
        redo->setEnabled(source && source->document()->isRedoAvailable());
        cut->setEnabled(source && source->textCursor().hasSelection());
        copy->setEnabled(cut->isEnabled());
        paste->setEnabled(source && source->canPaste());
        select->setEnabled(source);
    });
    editMenu->addSeparator();
    auto panelAction = [view](QPushButton *button) {
        auto action = view->addAction(button->text(), button, &QPushButton::click);
        action->setCheckable(true);
        action->setChecked(button->isChecked());
        connect(button, &QPushButton::toggled, action, &QAction::setChecked);
    };
    panelAction(sidebarToggle);
    panelAction(consoleToggle);
    panelAction(agentToggle);
    view->addSeparator();
    projectMenu->addAction("New file…", this, &Window::addFile);
    projectMenu->addAction("Add wiring to sketch", this, [this] {
        if (control || circuit->reviewing())
            return;
        if (document.circuit.isEmpty()) {
            circuit->load(emptyWiring());
            attachWiring();
        }
        switchView->setChecked(true);
    });
    projectMenu->addSeparator();
#ifdef Q_OS_LINUX
    tools->addAction("Set up Uno tools…", this, &Window::setupUno);
    tools->addSeparator();
#endif
    tools->addAction("Serial monitor", this, [this] {
        consoleToggle->setChecked(true);
        output->setCurrentWidget(monitor);
    });
    help->addAction("Keyboard shortcuts", this, [this] {
        QMessageBox::information(
            this, "Keyboard shortcuts",
            "Ctrl+N   New sketch\nCtrl+O   Open sketch\nCtrl+S   Save all\n"
            "Ctrl+Shift+E   Show files\nCtrl+Tab   Next tab\nCtrl+F   Find\nCtrl+G   Go to line\n"
            "Ctrl+B   Build\nF5   Run & Check\nEsc   Cancel build or wire\n"
            "F6   Switch focus between code and controls\nF8   First diagnostic");
    });
    help->addAction("About SiFlux", this, [this] {
        QMessageBox::about(this, "About SiFlux",
                           "Arduino AVR and ESP32 sketch editor with Uno simulation.\n"
                           "Build includes unsaved firmware edits. Run & Check also simulates it. "
                           "Review all sources before approving. Physical devices are disabled.");
    });
    auto cycle = [this](int step) {
        switchView->setChecked(false);
        if (const int count = tabs->count())
            tabs->setCurrentIndex((tabs->currentIndex() + step + count) % count);
        if (auto *edit = editor())
            edit->setFocus();
    };
    view->addAction("Files", QKeySequence("Ctrl+Shift+E"), this, &Window::showFiles);
    editMenu->addAction("Find", QKeySequence::Find, this, [this] {
        auto edit = editor();
        if (!edit) {
            showFiles();
            return;
        }
        const auto cursor = edit->textCursor();
        const auto selected = cursor.selectedText();
        if (cursor.hasSelection() && !selected.contains(QChar::ParagraphSeparator))
            find->setText(selected);
        switchView->setChecked(false);
        find->setFocus();
        find->selectAll();
    });
    editMenu->addAction("Find next", QKeySequence::FindNext, this, [this] { search(); });
    editMenu->addAction("Find previous", QKeySequence("Shift+F3"), this, [this] { search(true); });
    projectMenu->addAction("Sample pins and UART…", this, &Window::samplePins);
    projectMenu->addAction("Build", QKeySequence("Ctrl+B"), build, &QPushButton::click);
    projectMenu->addAction("Run && Check", QKeySequence(Qt::Key_F5), run, &QPushButton::click);
    tools->addAction("Go to first diagnostic", QKeySequence(Qt::Key_F8), this, [this] {
        if (!jump->isHidden())
            diagnostic();
    });
    new QShortcut(QKeySequence(Qt::Key_Escape), this, [this] {
        if (control)
            cancel->click();
        else if (switchView->isChecked())
            circuit->cancelWire();
        else if (editor())
            editor()->setFocus();
        else
            showFiles();
    });
    view->addAction("Next tab", QKeySequence("Ctrl+Tab"), this, [cycle] { cycle(1); });
    view->addAction("Previous tab", QKeySequence("Ctrl+Shift+Tab"), this, [cycle] { cycle(-1); });
    editMenu->addAction("Go to line…", QKeySequence("Ctrl+G"), this, [this] {
        auto edit = editor();
        if (!edit)
            return;
        bool ok = false;
        const int line =
            QInputDialog::getInt(this, "Go to line", "Line number", edit->textCursor().blockNumber() + 1, 1,
                                 edit->document()->blockCount(), 1, &ok);
        if (!ok)
            return;
        const auto block = edit->document()->findBlockByNumber(line - 1);
        if (!block.isValid())
            return;
        switchView->setChecked(false);
        edit->setTextCursor(QTextCursor(block));
        edit->centerCursor();
        edit->setFocus();
    });
    view->addAction("Switch focus", QKeySequence(Qt::Key_F6), this, [this] {
        if (editor() && editor()->hasFocus())
            build->setFocus();
        else if (editor())
            editor()->setFocus();
        else
            showFiles();
    });
}

void Window::remember() {
    settings.setValue("window/geometry", saveGeometry());
    settings.setValue("split/main", mainSplit->saveState());
    settings.setValue("split/content", contentSplit->saveState());
    settings.setValue("sidebar/visible", sidebarToggle->isChecked());
    settings.setValue("output/visible", consoleToggle->isChecked());
    settings.setValue("agent/visible", agentToggle->isChecked());
    agent->savePreferences(settings);
    settings.sync();
}

QMenuBar *Window::toolbar() {
    auto layout = static_cast<QVBoxLayout *>(centralWidget()->layout());
    auto header = new QWidget;
    header->setObjectName("header");
    layout->addWidget(header);
    auto bar = new QHBoxLayout(header);
    bar->setContentsMargins(6, 5, 10, 5);
    bar->setSpacing(8);
    auto menus = new QMenuBar;
    menus->setNativeMenuBar(false);
    menus->setMinimumWidth(130); // Qt moves trailing menus into its overflow button.
    bar->addWidget(menus);
    auto divider = [bar] {
        auto line = new QFrame;
        line->setObjectName("divider");
        line->setFixedSize(1, 20);
        bar->addWidget(line, 0, Qt::AlignVCenter);
    };
    divider();
    project = new SketchTitle;
    project->setObjectName("section");
    project->setSizePolicy(QSizePolicy::Ignored, QSizePolicy::Preferred);
    project->setMinimumWidth(120);
    bar->addWidget(project, 1);
    divider();
    auto button = [&](const QString &title, const QString &tip, auto callback) {
        auto b = new QPushButton(title);
        b->setObjectName("flat");
        b->setToolTip(tip);
        connect(b, &QPushButton::clicked, this, callback);
        bar->addWidget(b);
        return b;
    };
    switchView = new QPushButton("Show wiring");
    switchView->setCheckable(true);
    connect(switchView, &QPushButton::toggled, this, [this](bool show) {
        workspace->setCurrentIndex(show ? 1 : editor() ? 0 : 2);
        sidebar->setTabVisible(0, show);
        sidebar->setCurrentIndex(show ? 0 : 2);
        syncTree();
        switchView->setText(show ? "Show code" : "Show wiring");
        if (show)
            circuit->setFocus();
        else if (editor())
            editor()->setFocus();
    });
    board = new QComboBox;
    board->setAccessibleName("Target board");
    processor = new QComboBox;
    processor->setAccessibleName("Processor");
    processor->setToolTip("Processor and clock for the selected board");
    processor->hide();
#ifdef Q_OS_LINUX
    const auto profiles = localRequest("boards")["profiles"].toArray();
    for (const QJsonValue profile : profiles) {
        const auto name = profile["name"].toString();
        if (board->findText(name) < 0)
            board->addItem(name, profile["id"].toString());
    }
    connect(board, &QComboBox::currentIndexChanged, this, [this, profiles] {
        const QSignalBlocker blocker(processor);
        processor->clear();
        for (const QJsonValue profile : profiles) {
            const auto option = profile["processor"].toString();
            if (profile["name"].toString() == board->currentText() && !option.isEmpty())
                processor->addItem(option, profile["id"].toString());
        }
        processor->setVisible(processor->count() > 0);
    });
#else
    board->addItem("Arduino Uno", "uno");
#endif
    board->addItem("No board", "");
    board->setToolTip("Build target · Wiring and simulation require Uno.");
    bar->addWidget(board);
    bar->addWidget(processor);
    divider();
    cancel = button("Cancel", "Stop the active build · Esc", [this] {
        if (control) {
            if (circuit->active())
                lab_panel(control, 1);
            else
                lab_cancel(control);
            cancel->setEnabled(false);
            status->setText("Stopping tools…");
        }
    });
    cancel->hide();
    build = button("Build", "Compile trusted snapshot · Ctrl+B", [this] { start(false); });
    build->setObjectName("build");
    divider();
    run = button("Run && Check  F5", "Compile and measure D13 · F5", [this] { start(true); });
    run->setObjectName("primary");
    run->setIcon(glyph({{{3, 1}, {15, 8}, {3, 15}}}, true));

    auto tools = new QWidget;
    auto strip = new QHBoxLayout(tools);
    strip->setContentsMargins(6, 0, 12, 4);
    auto addFile = new QPushButton("+ File");
    addFile->setObjectName("flat");
    addFile->setToolTip("Add a header or C++ file");
    strip->addWidget(addFile);
    connect(addFile, &QPushButton::clicked, this, &Window::addFile);
    find = new QLineEdit;
    find->setClearButtonEnabled(true);
    find->setPlaceholderText("Find in tab    Ctrl+F");
    find->setFixedWidth(208);
    strip->addWidget(find);
    tabs->setCornerWidget(tools);
    connect(find, &QLineEdit::returnPressed, this, [this] { search(); });
    return menus;
}
void Window::addFile() {
    auto name = QInputDialog::getText(this, "Add file", "File name (.h, .cpp or AGENTS.md)");
    if (name.isEmpty())
        return;
    try {
        auto next = snapshot();
        if (next.files.contains(name))
            throw QString("File already exists.");
        if (name == instructionsFile)
            return agent->openInstructions();
        next.files.insert(name, "");
        next.validate();
        files.insert(name, "");
        rebuildTree();
        openFile(name);
        edited();
    } catch (const QString &error) {
        status->setText(error);
    }
}
QWidget *Window::inspector() {
    auto side = new QWidget;
    side->setMinimumWidth(280);
    auto layout = new QVBoxLayout(side);
    layout->setSpacing(12);
    layout->setContentsMargins(18, 14, 18, 16);
    auto title = new QHBoxLayout;
    title->addWidget(label("PIN INSPECTOR", "section"));
    title->addStretch();
    title->addWidget(label("D13 / PB5", "muted"));
    layout->addLayout(title);
    selection = new QComboBox;
    selection->setPlaceholderText("No measurement");
    selection->setAccessibleName("Measurement source");
    layout->addWidget(selection);
    origin = label("", "muted");
    layout->addWidget(origin);
    headline = label("", "result");
    headline->setWordWrap(true);
    layout->addWidget(headline);
    wave = new Wave;
    layout->addWidget(wave, 1);
    detail = label("", "values");
    detail->setTextInteractionFlags(Qt::TextSelectableByMouse);
    detail->setWordWrap(true);

    focus = new QPushButton("Zoom to measured interval");
    focus->setCheckable(true);
    layout->addWidget(focus);
    layout->addWidget(detail);
    connect(focus, &QPushButton::toggled, this, [this](bool zoomed) {
        focus->setText(zoomed ? "Show full trace" : "Zoom to measured interval");
    });
    explanation = label("Period     495–505 ms\nDuty       49–51% high\nWindow     0.5–4 s, 5+ periods\n\n"
                        "Uno at 16 MHz. Only GPIO edges count toward the verdict.",
                        "muted");
    blinkHelp = explanation->text();
    explanation->setWordWrap(true);
    layout->addWidget(label("CHECK CRITERIA", "section"));
    layout->addWidget(explanation);
    connect(selection, &QComboBox::currentIndexChanged, this, [this] {
        focus->setChecked(false);
        display();
    });
    connect(focus, &QPushButton::clicked, wave, &Wave::zoom);
    return side;
}
Source *Window::editor() const {
    return static_cast<Source *>(tabs->currentWidget());
}

QString Window::targetName() const {
    return processor->count() ? board->currentText() + " · " + processor->currentText()
                              : board->currentText();
}
QString Window::targetId() const {
    return (processor->count() ? processor : board)->currentData().toString();
}
Sketch Window::snapshot() const {
    Sketch copy{document.name, files, document.revision, {}, document.parent};
    copy.board = targetId();
    if (!document.circuit.isEmpty())
        copy.circuit = circuit->graph();
    return copy;
}
void Window::install(Sketch project, bool recovered) {
    agent->reset(true);
    installing = true;
    recovery.stop();
    while (tabs->count())
        delete tabs->widget(0);
    document = std::move(project);
    files = document.files;
    agent->setInstructionsEnabled(!recovered && document.revision.isEmpty() &&
                                  files.contains(instructionsFile));
    cursors.clear();
    for (auto it = files.begin(); it != files.end(); ++it) {
        auto text = it.value().toString();
        if (text.contains('\r')) {
            it.value() = text.replace("\r\n", "\n").replace('\r', '\n');
            document.files.insert(it.key(), text);
        }
    }
    add(document.main(), files.value(document.main()).toString());
    rebuildTree();
    const bool kit = !document.circuit.isEmpty();
    if (kit)
        board->setCurrentIndex(0);
    board->setEnabled(!kit && !control);
    bool custom = document.circuit.value("version").toInt() == 2;
    run->setText(custom ? "Run  F5" : "Run && Check  F5");
    run->setToolTip(custom ? "Run interactive digital simulation · F5" : "Compile and measure D13 · F5");
    switchView->setVisible(kit);
    if (kit)
        circuit->load(document.circuit);
    agent->setCircuit(kit ? circuit : nullptr);
    switchView->setChecked(kit);
    sidebar->setCurrentIndex(kit ? 0 : 2);
    workspace->setCurrentIndex(kit ? 1 : 0);
    syncTree();
    installing = false;
    if (kit)
        circuit->setFocus();
    else
        editor()->setFocus();
    dirty = recovered;
    built.clear();
    sampled = {};
    measuredInput.clear();
    serialTail.clear();
    jump->hide();
    last = {};
    selection->clear();
    selection->setCurrentIndex(-1);
    display();
    logs->setPlainText("Ctrl+B   Compile for the selected board\nF5       Uno only · Check D13 over "
                       "four virtual seconds.");
    if (document.circuit.value("version").toInt() == 2)
        logs->setPlainText("Drag a part from the library. Click two pins to wire them. Esc cancels.\n"
                           "Show code edits firmware. F5 runs grounded contacts and resistor-fed LEDs on "
                           "separate pins D2–D13.");
    else if (kit)
        logs->setPlainText("Button circuit  ·  Run & Check to measure D2 and D13.\n"
                           "See the circuit for the fixed stimulus. Use Show code to edit firmware.");
    status->setText(recovered ? "Unsaved draft restored" : "Ready");
    locate();
}
QStringList Window::selectedFiles() const {
    QStringList names;
    auto root = tree->topLevelItem(0);
    for (int i = 0; i < root->childCount(); ++i) {
        auto item = root->child(i);
        if (item->isSelected())
            names << item->data(0, Qt::UserRole).toString();
    }
    return names;
}
void Window::fileMenu(QPoint point) {
    auto item = tree->itemAt(point);
    const bool onFile = item && item->parent();
    if (onFile && !item->isSelected())
        tree->setCurrentItem(item, 0, QItemSelectionModel::ClearAndSelect);
    const auto names = onFile ? selectedFiles() : QStringList{};
    FileMenu menu(this);
    connect(&menu, &QMenu::aboutToHide, &menu, [] { QToolTip::hideText(); });
    auto disable = [](QAction *action, const QString &reason) {
        action->setToolTip(reason);
        action->setEnabled(false);
    };
    if (!names.isEmpty()) {
        const bool single = names.size() == 1;
        menu.addAction(single ? "Open" : "Open selected", this, [this, names] { openFiles(names); });
        bool hasTab = false;
        for (int i = 0; i < tabs->count(); ++i)
            hasTab |= names.contains(tabs->tabText(i));
        auto close = menu.addAction(single ? "Close tab" : "Close selected tabs", this,
                                    [this, names] { closeFiles(names); });
        if (!hasTab)
            disable(close, single ? "This file has no open editor tab."
                                  : "None of the selected files have open editor tabs.");
        menu.addSeparator();
        menu.addAction(single ? "Copy name" : "Copy names", this,
                       [names] { QApplication::clipboard()->setText(names.join('\n')); });
        auto paths = menu.addAction(single ? "Copy path" : "Copy paths", this, [this, names] {
            QStringList paths;
            for (const auto &name : names)
                paths << book.directory(document) + "/" + name;
            QApplication::clipboard()->setText(paths.join('\n'));
        });
        if (document.revision.isEmpty())
            disable(paths, "Save the project first to give its files a path.");
        menu.addSeparator();
        auto rename = menu.addAction("Rename…\tF2", this, [this, names] { renameFile(names.first()); });
        auto duplicate = menu.addAction("Duplicate", this, [this, names] { duplicateFiles(names); });
        auto remove = menu.addAction("Delete…\tDel", this, [this, names] { deleteFiles(names); });
        if (names.contains(document.main()) || names.contains("circuit.json") ||
            names.contains(instructionsFile)) {
            const QString reason =
                names.contains(instructionsFile)
                    ? "AGENTS.md has a fixed name. Turn instructions off in Project agent."
                : !single ? "Select only .h and .cpp files. The main sketch and circuit are protected."
                : names.contains(document.main())
                    ? "The main sketch is protected. Use Save As to create a renamed project."
                    : "The circuit belongs to the project. Open it in the wiring editor.";
            for (auto action : {rename, duplicate, remove})
                disable(action, reason);
        } else if (!single)
            disable(rename, "Select one file to rename it.");
        menu.addSeparator();
    } else {
        menu.addAction("Open all sources", this, [this] { openFiles(files.keys()); });
        auto close = menu.addAction("Close all tabs", this, [this] { closeFiles(files.keys()); });
        if (!tabs->count())
            disable(close, "There are no open editor tabs.");
        menu.addSeparator();
    }
    menu.addAction("Select all files\tCtrl+A", tree, &QTreeWidget::selectAll);
    menu.addAction("New file…", this, &Window::addFile);
    menu.addAction("Save all\tCtrl+S", this, [this] { save(); });
    menu.exec(tree->viewport()->mapToGlobal(point));
}
void Window::openFiles(const QStringList &names) {
    for (const auto &name : names)
        openFile(name);
    if (names.contains("circuit.json"))
        switchView->setChecked(true);
}
void Window::closeFiles(const QStringList &names) {
    for (int i = tabs->count() - 1; i >= 0; --i)
        if (names.contains(tabs->tabText(i)))
            closeTab(i);
}
void Window::renameFile(const QString &name) {
    if (!files.contains(name) || name == document.main() || name == instructionsFile)
        return;
    const auto replacement =
        QInputDialog::getText(this, "Rename file", "New name (.h or .cpp)", QLineEdit::Normal, name);
    if (replacement.isEmpty() || replacement == name)
        return;
    try {
        auto next = snapshot();
        if (replacement == instructionsFile || files.keys().contains(replacement, Qt::CaseInsensitive))
            throw QString("File already exists. Choose a distinct name.");
        next.files.insert(replacement, next.files.take(name));
        next.validate();
        files = next.files;
        if (cursors.contains(name))
            cursors.insert(replacement, cursors.take(name));
        for (int i = 0; i < tabs->count(); ++i)
            if (tabs->tabText(i) == name)
                tabs->setTabText(i, replacement);
        rebuildTree();
        agent->refreshSource();
        edited();
        status->setText("Renamed to " + replacement + " · Check #include lines before saving.");
    } catch (const QString &error) {
        status->setText(error);
    }
}
void Window::duplicateFiles(const QStringList &names) {
    if (names.isEmpty())
        return;
    try {
        auto next = snapshot();
        QStringList copies;
        for (const auto &name : names) {
            if (!files.contains(name) || name == document.main() || name == instructionsFile)
                return;
            const auto ext = name.mid(name.lastIndexOf('.'));
            const auto stem = name.chopped(ext.size());
            QString copy;
            int n = 1;
            do {
                const auto suffix = n == 1 ? QString("_copy") : QString("_copy%1").arg(n);
                copy = stem.left(32 - suffix.size()) + suffix + ext;
                ++n;
            } while (next.files.keys().contains(copy, Qt::CaseInsensitive));
            next.files.insert(copy, files.value(name));
            copies << copy;
        }
        next.validate();
        files = next.files;
        rebuildTree();
        openFiles(copies);
        edited();
    } catch (const QString &error) {
        status->setText(error);
    }
}
void Window::deleteFiles(const QStringList &names) {
    if (names.isEmpty())
        return;
    for (const auto &name : names)
        if (!files.contains(name) || name == document.main() || name == instructionsFile)
            return;
    if (QMessageBox::warning(this, "Delete files",
                             "Remove these files from the project and discard their unsaved edits?\n\n" +
                                 names.join("\n") + "\n\nDisk files are removed only when you save.",
                             QMessageBox::Yes | QMessageBox::Cancel, QMessageBox::Cancel) != QMessageBox::Yes)
        return;
    closeFiles(names);
    for (const auto &name : names) {
        files.remove(name);
        cursors.remove(name);
    }
    rebuildTree();
    edited();
    status->setText("Removed from project · Save to apply changes");
}
void Window::showFiles() {
    sidebarToggle->setChecked(true);
    sidebar->setCurrentIndex(2);
    tree->setFocus();
    tree->expandAll();
    if (!tree->currentItem())
        tree->setCurrentItem(tree->topLevelItem(0)->child(0));
}
void Window::rebuildTree() {
    tree->clear();
    auto root = new QTreeWidgetItem(tree, QStringList{document.name});
    root->setFlags(root->flags() & ~Qt::ItemIsSelectable);
    auto font = tree->font();
    font.setBold(true);
    root->setFont(0, font);
    root->setIcon(0, glyph({{{1, 4}, {6, 4}, {8, 6}, {15, 6}, {15, 14}, {1, 14}, {1, 4}}}));
    auto names = files.keys();
    names.removeAll(document.main());
    names.removeAll(instructionsFile);
    names.sort(Qt::CaseInsensitive);
    if (files.contains(instructionsFile))
        names.append(instructionsFile);
    names.prepend(document.main());
    if (!document.circuit.isEmpty())
        names.append("circuit.json");
    for (const auto &name : names) {
        auto row = new QTreeWidgetItem(root, QStringList{name});
        row->setData(0, Qt::UserRole, name);
        row->setIcon(
            0,
            name == "circuit.json"
                ? glyph({{{2, 8}, {5, 8}, {5, 4}, {11, 4}, {11, 12}, {5, 12}, {5, 8}}, {{11, 8}, {14, 8}}})
                : glyph({{{4, 2}, {9, 2}, {13, 6}, {13, 14}, {4, 14}, {4, 2}}, {{9, 2}, {9, 6}, {13, 6}}}));
    }
    root->setExpanded(true);
    syncTree();
}
void Window::syncTree() {
    static const auto modified = glyph({{{7, 7}, {9, 7}, {9, 9}, {7, 9}, {7, 7}}});
    auto root = tree->topLevelItem(0);
    if (!root)
        return;
    const auto active =
        switchView->isChecked() ? QString("circuit.json") : tabs->tabText(tabs->currentIndex());
    QTreeWidgetItem *selected = nullptr;
    for (int i = 0; i < root->childCount(); ++i) {
        auto item = root->child(i);
        const auto name = item->data(0, Qt::UserRole).toString();
        const bool changed = files.value(name) != document.files.value(name);
        item->setText(0, name + (changed ? "  ●" : ""));
        item->setToolTip(0, changed ? name + " · Unsaved" : name);
        if (name == active)
            selected = item;
    }
    if (tree->currentItem() != selected && tree->selectedItems().size() <= 1)
        tree->setCurrentItem(selected, 0, QItemSelectionModel::ClearAndSelect);
    for (int i = 0; i < tabs->count(); ++i) {
        const auto name = tabs->tabText(i);
        const bool changed = files.value(name) != document.files.value(name);
        tabs->setTabToolTip(i, changed ? name + " · Unsaved" : name);
        tabs->setTabIcon(i, changed ? modified : QIcon());
    }
}
void Window::openFile(const QString &name) {
    if (!files.contains(name))
        return;
    switchView->setChecked(false);
    int index = 0;
    while (index < tabs->count() && tabs->tabText(index) != name)
        ++index;
    if (index == tabs->count())
        add(name, files.value(name).toString());
    tabs->setCurrentIndex(index);
    if (cursors.contains(name)) {
        const auto [anchor, position] = cursors.take(name);
        auto cursor = editor()->textCursor();
        cursor.setPosition(anchor);
        cursor.setPosition(position, QTextCursor::KeepAnchor);
        editor()->setTextCursor(cursor);
    }
    syncTree();
    editor()->setFocus();
}
void Window::closeTab(int index) {
    if (index < 0 || index >= tabs->count())
        return;
    auto source = static_cast<Source *>(tabs->widget(index));
    const auto cursor = source->textCursor();
    cursors.insert(tabs->tabText(index), {cursor.anchor(), cursor.position()});
    tabs->removeTab(index);
    source->deleteLater();
    if (editor())
        editor()->setFocus();
    else
        showFiles();
}
void Window::add(const QString &name, const QString &text) {
    auto edit = new Source(text, name != instructionsFile);
    if (!files.contains(name)) {
        files.insert(name, edit->sourceText());
        rebuildTree();
    }
    const int index = tabs->addTab(edit, name);
    auto close = new QToolButton;
    close->setObjectName("closeEditor");
    close->setIcon(glyph({{{4, 4}, {12, 12}}, {{4, 12}, {12, 4}}}));
    close->setFixedSize(26, 20);
    close->setFocusPolicy(Qt::NoFocus);
    close->setAccessibleName("Close tab");
    close->setToolTip("Close tab · Ctrl+W");
    tabs->tabBar()->setTabButton(index, QTabBar::RightSide, close);
    connect(close, &QToolButton::clicked, this, [this, edit] { closeTab(tabs->indexOf(edit)); });
    edit->warning = [this](QString text) { status->setText(text); };
    edit->changed = [this, edit] {
        const int index = tabs->indexOf(edit);
        if (index < 0)
            return;
        const auto name = tabs->tabText(index);
        const bool wasModified = files.value(name) != document.files.value(name);
        files.insert(name, edit->sourceText());
        if (wasModified != (files.value(name) != document.files.value(name)))
            syncTree();
        edited();
        agent->refreshSource();
    };
    connect(edit, &QPlainTextEdit::cursorPositionChanged, this, &Window::locate);
}
void Window::edited() {
    if (installing)
        return;
    if (panelTimer.isActive())
        cancel->click();
    ++changeNumber;
    dirty = true;
    if (!document.circuit.isEmpty())
        circuit->measure({});
    if (!recovery.isActive())
        recovery.start();
    jump->hide();
    if (!last.isEmpty() && selection->count() > 0)
        selection->setItemText(selection->currentIndex(), "Previous snapshot");
    locate();
}
void Window::locate() {
    if (installing)
        return;
    if (!editor())
        location->clear();
    else {
        auto cursor = editor()->textCursor();
        location->setText(QString("%1   ·   Ln %2, Col %3   ·   UTF-8")
                              .arg(dirty ? "Unsaved" : "Local")
                              .arg(cursor.blockNumber() + 1)
                              .arg(cursor.positionInBlock() + 1));
    }
    const auto title = document.main() + (dirty ? " *" : "");
    if (project->text() != title)
        project->setText(title);
    const auto tooltip =
        title + "\n" + (document.revision.isEmpty() ? book.path() : book.directory(document));
    if (project->toolTip() != tooltip)
        project->setToolTip(tooltip);
    setWindowTitle(document.name + (dirty ? " *" : "") + "  —  SiFlux");
}
void Window::search(bool backward) {
    if (!editor() || find->text().isEmpty())
        return;
    auto edit = editor();
    QTextDocument::FindFlags flags;
    if (backward)
        flags |= QTextDocument::FindBackward;
    if (!edit->find(find->text(), flags)) {
        auto previous = edit->textCursor();
        edit->moveCursor(backward ? QTextCursor::End : QTextCursor::Start);
        if (!edit->find(find->text(), flags)) {
            edit->setTextCursor(previous);
            status->setText("No match in this tab");
            return;
        }
    }
    edit->setFocus();
}
bool Window::save(bool copy) {
    circuit->commitProperty();
    try {
        auto next = snapshot();
        if (copy || next.revision.isEmpty()) {
            // An existing directory as the initial path would open inside the original sketch.
            auto suggested = next.revision.isEmpty() ? next.name : next.name.left(27) + "_copy";
            auto initial = book.parentOf(next) + "/" + suggested;
            if (QFileInfo::exists(initial))
                initial = book.parentOf(next);
            const auto path = QFileDialog::getSaveFileName(
                this, "Save project as a new folder", initial, {}, nullptr,
                QFileDialog::DontResolveSymlinks | QFileDialog::DontConfirmOverwrite);
            if (path.isEmpty())
                return false;
            book.chooseDestination(next, path);
        }
        QStringList removed;
        if (!next.revision.isEmpty()) {
            const auto disk = book.open(next.name, next.parent);
            if (disk.revision != next.revision)
                throw QString("Files changed on disk. Use Save as to keep both versions.");
            for (const auto &name : disk.files.keys())
                if (!next.files.contains(name))
                    removed << name;
            if (!removed.isEmpty() &&
                QMessageBox::warning(this, "Save file changes",
                                     "Saving will remove these original files from disk:\n\n" +
                                         removed.join("\n") + "\n\nSave As keeps the original project.",
                                     QMessageBox::Save | QMessageBox::Cancel,
                                     QMessageBox::Cancel) != QMessageBox::Save)
                return false;
        }
        book.recover(snapshot());
        book.save(next, removed);
        recovery.stop();
        const auto oldMain = document.main();
        document = next;
        files = document.files;
        if (oldMain != document.main()) {
            if (cursors.contains(oldMain))
                cursors.insert(document.main(), cursors.take(oldMain));
            for (int i = 0; i < tabs->count(); ++i)
                if (tabs->tabText(i) == oldMain)
                    tabs->setTabText(i, document.main());
        }
        rebuildTree();
        agent->refreshSource();
        dirty = false;
        status->setText("Saved all files   ·   " + next.name);
        locate();
        return true;
    } catch (const QString &error) {
        QMessageBox::warning(this, "Save failed", error);
        return false;
    }
}
bool Window::leave() {
    circuit->commitProperty();
    if (!dirty)
        return true;
    auto decision = QMessageBox::question(
        this, "Unsaved files", "Save your changes to " + document.name + "?",
        QMessageBox::Save | QMessageBox::Discard | QMessageBox::Cancel, QMessageBox::Save);
    if (decision == QMessageBox::Save)
        return save();
    if (decision != QMessageBox::Discard)
        return false;
    try {
        book.discard();
        recovery.stop();
        return true;
    } catch (const QString &error) {
        status->setText(error);
        return false;
    }
}
void Window::change(bool create, bool circuit) {
    if (control) {
        status->setText("Cancel the running build first.");
        return;
    }
    try {
        auto next = Sketch::blank("Untitled");
        if (!create) {
            const auto path = QFileDialog::getOpenFileName(this, "Open project", book.parentOf(document),
                                                           "Arduino sketches (*.ino)", nullptr,
                                                           QFileDialog::DontResolveSymlinks);
            if (path.isEmpty())
                return;
            next = book.openFile(path);
        }
        if (create && circuit) {
            next.circuit = emptyWiring();
            next.validate();
        }
        if (leave()) {
            if (!create && book.directory(document) == book.directory(next) && !document.revision.isEmpty())
                next = book.open(next.name, next.parent);
            install(next);
        }
    } catch (const QString &error) {
        QMessageBox::warning(this, "Sketch unavailable", error);
    }
}
void Window::offerRecovery() {
    const auto draft = book.draft();
    if (draft) {
        if (QMessageBox::question(
                this, "Recover unsaved changes", "Restore all unsaved files in " + draft->name + "?",
                QMessageBox::Yes | QMessageBox::Discard, QMessageBox::Yes) == QMessageBox::Discard)
            book.discard();
        else
            install(*draft, true);
    }
}
void Window::attachWiring() {
    document.circuit = emptyWiring();
    board->setEnabled(false);
    agent->setCircuit(circuit);
    switchView->show();
    run->setText("Run  F5");
    run->setToolTip("Run interactive digital simulation · F5");
    rebuildTree();
    edited();
}

void Window::samplePins() {
    if (board->currentData() != "uno") {
        status->setText("Pin sampling requires Arduino Uno.");
        return;
    }
    if (control || circuit->reviewing())
        return;
    if (document.circuit.value("version") == 1) {
        status->setText("Use F5 for the fixed button kit.");
        return;
    }
    QStringList modes{"Observe only"};
    QList<int> pins{0};
    if (!document.circuit.isEmpty()) {
        const auto plan =
            wiring(QJsonDocument(circuit->graph()).toJson()).value("interactive")["inputs"].toObject();
        for (auto it = plan.begin(); it != plan.end(); ++it) {
            const int pin = it.value().toObject().value("pin").toInt();
            modes << QString("Press and release %1 · D%2").arg(it.key()).arg(pin);
            pins << pin;
        }
    }
    bool ok = false;
    const auto selected = QInputDialog::getItem(
        this, "Sample pins and UART", "D2–D13 · 3 seconds of host time. Short pulses may be missed.", modes,
        0, false, &ok);
    if (ok && modes.contains(selected))
        start(true, pins[modes.indexOf(selected)]);
}
void Window::start(bool simulate, int pin, bool requested) {
    circuit->commitProperty();
    if (control || circuit->reviewing())
        return;
    if (board->currentData().toString().isEmpty()) {
        status->setText("Select a board first.");
        return;
    }
    if ((simulate || !document.circuit.isEmpty()) && board->currentData() != "uno") {
        status->setText("Simulation and wiring require Arduino Uno.");
        return;
    }
    try {
        const auto sketch = snapshot();
        if (simulate && !sketch.circuit.isEmpty() && !circuit->issue().isEmpty()) {
            switchView->setChecked(true);
            status->setText(circuit->issue());
            return;
        }
        if (pin > 0) {
            const auto inputs =
                wiring(QJsonDocument(sketch.circuit).toJson()).value("interactive")["inputs"].toObject();
            if (std::none_of(inputs.begin(), inputs.end(),
                             [pin](QJsonValue item) { return item["pin"].toInt() == pin; })) {
                status->setText("Select a wired contact for the test.");
                return;
            }
        }
        const auto bytes = sketch.request(simulate, pin);
        if (qEnvironmentVariableIsEmpty("M1A_HOME")) {
            sampled = {};
            built.clear();
            serialTail.clear();
#ifdef Q_OS_LINUX
            setupUno();
#else
            logs->setPlainText("Uno tools unavailable. Run python3 tools/provision.py from the project and "
                               "relaunch. M1A_HOME overrides the default location.\nEditing, saving and "
                               "circuit design work without the tools.");
            consoleToggle->setChecked(true);
            output->setCurrentIndex(0);
            status->setText("Missing M1A_HOME");
#endif
            return;
        }
        auto prompt = QString("Compile %1 for %2?\n\n%3\n\nOnly continue if you trust every project "
                              "file, including closed files. The local "
                              "compiler can read your files. This build has no hostile-code sandbox.")
                          .arg(sketch.name, targetName(), firmwareFiles(sketch.files).keys().join(", "));
        if (simulate)
            prompt += "\n\nThe compiled image will also run in simavr.";
        if (pin >= 0)
            prompt += "\n\nSample D2–D13 and UART0 for 3 host seconds. " +
                      (pin ? QString("Close D%1 for the middle second, then release.").arg(pin)
                           : QString("Observe only."));
        if (requested)
            prompt.prepend("Requested by Codex · You can review results before sharing.\n\n");
        if (QMessageBox::question(this, "Trust this snapshot?", prompt,
                                  QMessageBox::Yes | QMessageBox::Cancel,
                                  QMessageBox::Cancel) != QMessageBox::Yes)
            return;
        if (control || snapshot().request(simulate, pin) != bytes) {
            status->setText("Snapshot changed. Request the run again.");
            return;
        }
        agentJob = requested;
        samplePin = pin;
        sampled = {};
        simulated = simulate;
        built = bytes;
        serialTail.clear();
        run->setEnabled(false);
        build->setEnabled(false);
        board->setEnabled(false);
        processor->setEnabled(false);
        cancel->show();
        cancel->setEnabled(true);
        consoleToggle->setChecked(true);
        output->setCurrentIndex(0);
        jump->hide();
        logs->setPlainText("Compiling a private snapshot with Arduino CLI…");
        status->setText("Running   ·   Esc cancels");
        control = lab_control();
        if (simulate && pin < 0 && sketch.circuit["version"].toInt() == 2) {
            port->setEnabled(false);
            if (port->currentIndex() == 0)
                monitor->beginLive();
            panelTimer.start();
        }
        job.setFuture(QtConcurrent::run([handle = control, bytes] { return invoke(handle, bytes); }));
    } catch (const QString &error) {
        status->setText(error);
    }
}
void Window::pollUart() {
    if (port->currentIndex() != 0)
        return;
    char bytes[4096];
    const auto total = lab_uart(control, monitor->received, bytes);
    if (total > quint64(monitor->received)) {
        if (!monitor->received && circuit->active() && panelTimer.isActive()) {
            output->setCurrentWidget(monitor);
            consoleToggle->setChecked(true);
        }
        serialTail = QByteArray(bytes, std::min<quint64>(total, sizeof bytes));
        serialTotal = total;
        serialState = "Live snapshot";
        monitor->updateLive(total, serialTail);
    }
}
void Window::finish() {
    const auto result = job.result();
    const bool custom = panelTimer.isActive();
    panelTimer.stop();
    if (custom) {
        if (port->currentIndex() == 0) {
            pollUart();
            serialState = result.contains("error") ? "Incomplete" : "Stopped";
            monitor->endLive(!result.contains("error"));
        }
        port->setEnabled(true);
    }
    if (circuit->active())
        circuit->endPanel();
    cancel->setText("Cancel");
    lab_release(control);
    control = nullptr;
    cancel->hide();
    board->setEnabled(document.circuit.isEmpty());
    processor->setEnabled(true);
    build->setEnabled(true);
    run->setEnabled(board->currentData() == "uno");
    const bool stale = snapshot().request(simulated, samplePin) != built;
    auto error = result["error"].toString();
    if (!error.isEmpty()) {
        status->setText(error == "cancelled" ? "Cancelled" : "Could not complete build or simulation");
        if (custom && error != "cancelled") {
            consoleToggle->setChecked(true);
            output->setCurrentIndex(0);
        }
        auto text = result["log"].toString();
        static const QRegularExpression ansi(R"(\x1b\[[0-9;]*m)");
        text.remove(ansi);
        logs->setPlainText(targetName() + " · " + error + "\n" + text);
        if (!stale && text.contains("<sketch>/"))
            jump->show();
    } else {
        logs->setPlainText(
            QString("Compiled  ·  %5  ·  %1 bytes  ·  %2 ms\n%3\nApplication SHA-256  %4")
                .arg(result["flash_bytes"].toInt())
                .arg(result["compile_ms"].toInt())
                .arg(result["run"].toString(), result["flash_sha256"].toString(), targetName()));
        status->setText(custom ? "Simulation stopped" : "Build complete");
        if (samplePin >= 0) {
            selection->clear();
            last = {};
            measuredInput.clear();
            display();
            sampleBuild = logs->toPlainText().toUtf8();
            sampled = result["probe"].toObject();
            sampled["backend"] = result["interactive"]["backend"];
            sampled["run"] = result["run"];
            sampled["samples_sha256"] = result["samples_sha256"];
            display();
            const auto &pins = sampled;
            QStringList report{"", "Pin samples · simavr 1.7 · host milliseconds",
                               pins["coverage"].toString(),
                               QString("UART0 · %1 bytes received · %2 omitted")
                                   .arg(pins["uart_total"].toInteger())
                                   .arg(pins["uart_omitted"].toInteger())};
            if (samplePin)
                report << QString("Stimulus · close D%1 then release · host commands %2")
                              .arg(samplePin)
                              .arg(QString::fromUtf8(
                                  QJsonDocument(pins["commands"].toArray()).toJson(QJsonDocument::Compact)));
            for (int i = 2; i <= 13; ++i) {
                const auto name = "D" + QString::number(i);
                const auto pin = pins.value("pins")[name].toObject();
                QStringList changes;
                for (const auto &entry : pin["samples"].toArray()) {
                    const auto sample = entry.toArray();
                    changes << QString("%1 ms %2 %3")
                                   .arg(sample[0].toInteger())
                                   .arg(sample[1].toBool() ? "OUT" : "IN",
                                        sample[2].toBool() ? "HIGH" : "LOW");
                }
                if (pin["omitted"].toInt())
                    changes << QString("%1 omitted").arg(pin["omitted"].toInt());
                report << name + "   " + changes.join("  →  ");
            }
            logs->appendPlainText(report.join('\n'));
            status->setText("Sampled D2–D13 · UART0 · see Build output");
        } else if (simulated && !custom) {
            sidebar->setCurrentIndex(1);
            measuredInput = built;
            last = result["measurement"].toObject();
            if (!stale && last.contains("input_changes"))
                circuit->measure(last);
            selection->clear();
            selection->addItem(stale ? "Previous snapshot" : "Last simulation");
            selection->setCurrentIndex(0);
            focus->setChecked(false);
            display();
            status->setText("Compiled   ·   D13 " + last["verdict"].toString());
        }
    }
    if (stale)
        status->setText(status->text() + "   ·   source changed during build");
    if (agentJob) {
        agentJob = false;
        const bool stopped = closing || stale || error == "cancelled";
        CodexPanel::Evidence fresh;
        if (!stopped) {
            for (const auto &item : agent->evidence()) {
                if (item.first == "Build output" || (error.isEmpty() && simulated))
                    fresh.append(item);
            }
        }
        agent->completed(fresh, status->text());
    }
    if (closing)
        close();
    else if (restarting && !stale && error.isEmpty()) {
        restarting = false;
        start(true);
    }
    restarting = false;
}
void Window::diagnostic() {
    if (snapshot().request(simulated, samplePin) != built)
        return;
    static const QRegularExpression line(
        R"(<sketch>/([A-Za-z0-9_]+\.(?:ino|cpp|h)):(\d+)(?::(\d+))?:\s*(?:fatal )?error:)");
    const auto match = line.match(logs->toPlainText());
    QString file = match.captured(1);
    if (file == "blink.ino")
        file = document.main();
    if (files.contains(file)) {
        openFile(file);
        auto source = editor();
        auto block = source->document()->findBlockByNumber(match.captured(2).toInt() - 1);
        if (block.isValid()) {
            QTextCursor at(block);
            at.movePosition(QTextCursor::Right, QTextCursor::MoveAnchor,
                            std::clamp(match.captured(3).toInt() - 1, 0, block.length() - 1));
            source->setTextCursor(at);
            source->centerCursor();
            source->setFocus();
            return;
        }
    }
    status->setText("No matching source location in retained diagnostics.");
}
void Window::display() {
    if (!sampled.isEmpty()) {
        QByteArray uart;
        if (port->currentIndex() == 0)
            for (auto byte : sampled["uart"].toArray())
                uart += char(byte.toInt());
        monitor->capture(uart);
        return;
    }
    if (selection->currentIndex() < 0 || last.isEmpty()) {
        const bool custom = document.circuit.value("version").toInt() == 2;
        selection->setPlaceholderText("No measurement");
        headline->setText(custom ? "Digital simulation" : "Ready to measure");
        headline->setStyleSheet("color:#aaaeb4");
        origin->setText(custom ? "Custom wiring" : "D2 / PD2   →   D13 / PB5");
        detail->hide();
        detail->clear();
        wave->showTrace({}, false);
        monitor->capture({});
        explanation->setText(
            custom ? "F5 runs supported digital wiring. Live pin levels appear below the circuit."
                   : "Run and check to measure D13 after each stimulus transition.");
        focus->setVisible(false);
        focus->setEnabled(false);
        return;
    }
    auto data = last;
    auto m = data["measured"].toObject();
    focus->setVisible(!data.contains("input_changes"));
    focus->setEnabled(!m.isEmpty());
    wave->showTrace(data, focus->isChecked());
    const auto verdict = data["verdict"].toString();
    auto reason = data["reason"].toString().replace('_', ' ');
    if (reason == "period")
        reason = "Period out of range";
    else if (reason == "within bounds")
        reason = "Within limits";
    headline->setText(verdict.toUpper() + "  " + reason);
    headline->setStyleSheet(verdict == "pass" ? "color:#b7d4c5" : "color:#e7ac96");
    origin->setText(data["backend"].toString());
    QString text;
    explanation->setText(blinkHelp);
    if (data.contains("input_changes")) {
        explanation->setText("D2 / PD2   →   D13 / PB5\n\nEach stimulus transition should drive D13 "
                             "within 1 ms. LED state is qualitative.");
        text = "D13 response in clock cycles\n";
        auto cycles = data["response_cycles"].toArray();
        for (int i = 0; i < cycles.size(); ++i)
            text += QString("\n%1 %2    %3")
                        .arg(i % 2 ? "Release" : "Press  ")
                        .arg(i / 2 + 1)
                        .arg(cycles[i].toInt());
    }
    if (!m.isEmpty()) {
        auto period = m["period_cycles"].toDouble();
        text = QString("Period       %1 ms\nDuty         %2 %\n\nRise         %3 cycles\nFall         %4 "
                       "cycles\nNext rise    %5 "
                       "cycles")
                   .arg(1000 * period / data["clock_hz"].toDouble(), 0, 'f', 6)
                   .arg(100 * m["high_cycles"].toDouble() / period, 0, 'f', 4)
                   .arg(m["rise"].toInt())
                   .arg(m["fall"].toInt())
                   .arg(m["next_rise"].toInt());
    }
    if (data["first_violation_cycle"].isDouble())
        text += "\nFirst fault  " + QString::number(data["first_violation_cycle"].toInt()) + " cycles";
    if (data["truncated"].toBool())
        text += "\nTrace overflow";
    if (data["omitted"].toInt())
        text += QString("\n%1 events outside view").arg(data["omitted"].toInt());
    detail->setText(text);
    detail->setVisible(!text.isEmpty());
    QByteArray uart;
    if (port->currentIndex() == 0)
        for (auto byte : data["uart"].toArray())
            uart += char(byte.toInt());
    monitor->capture(uart);
}
void Window::closeEvent(QCloseEvent *event) {
    if (control) {
        closing = true;
        lab_cancel(control);
        event->ignore();
        return;
    }
    closing = false;
    if (!leave())
        event->ignore();
    else {
        try {
            if (!chatsReadable)
                throw QString("The previous chat history could not be read and will be preserved.");
            book.saveChats(agent->saveChats());
        } catch (const QString &error) {
            if (QMessageBox::question(this, "Chats not saved", error + "\nClose without saving chat history?",
                                      QMessageBox::Yes | QMessageBox::No,
                                      QMessageBox::No) != QMessageBox::Yes) {
                event->ignore();
                return;
            }
        }
        remember();
        event->accept();
    }
}
Window::~Window() {
    if (control) {
        lab_cancel(control);
        job.waitForFinished();
        lab_release(control);
    }
}
