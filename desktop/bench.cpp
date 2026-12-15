// Same frontend as siflux. No compiler, devices or Qt Test in this probe.
#include "window.h"
#include <QApplication>
#include <QFile>
#include <QJsonArray>
#include <QJsonDocument>
#include <QPainter>
#include <QSet>
#include <QTemporaryDir>
#include <cmath>
#include <cstdio>
#ifdef Q_OS_LINUX
#include <sys/resource.h>
#include <unistd.h>
#endif

namespace {
void report(QJsonObject data) {
#ifdef Q_OS_LINUX
    QFile file("/proc/self/statm");
    if (!file.open(QIODevice::ReadOnly))
        std::abort();
    data["rss_bytes"] = file.readAll().split(' ').value(1).toLongLong() * sysconf(_SC_PAGESIZE);
    rusage usage{};
    getrusage(RUSAGE_SELF, &usage);
    data["peak_bytes"] = qint64(usage.ru_maxrss) * 1024;
    data["cpu_us"] = qint64(usage.ru_utime.tv_sec + usage.ru_stime.tv_sec) * 1000000 +
                     usage.ru_utime.tv_usec + usage.ru_stime.tv_usec;
#endif
    std::puts(QJsonDocument(data).toJson(QJsonDocument::Compact).constData());
    std::fflush(stdout);
}
} // namespace

struct Benchmark : QObject {
    Window &w;
    QString mode;
    int n = 0;
    QElapsedTimer clock;
    QTimer sample;
    Benchmark(Window &window, QString mode) : w(window), mode(mode) {
        w.editor()->viewport()->installEventFilter(this);
        connect(&sample, &QTimer::timeout, this, [this] { done(); });
    }
    bool eventFilter(QObject *obj, QEvent *event) override {
        if (event->type() == QEvent::Paint) {
            obj->removeEventFilter(this);
            QTimer::singleShot(0, this, [this] { ready(); });
        }
        return false;
    }
    // Raster workload only. Tile 20 copies of the live renderer, adding
    // three synthetic routes per kit to reach 100 parts and 200 wires.
    void canvas(bool replay) {
        QFile circuit(QString(SIFLUX_ROOT) + "/fixtures/button.json");
        if (!circuit.open(QIODevice::ReadOnly))
            std::abort();
        auto data = wiring(circuit.readAll());
        auto board = w.circuit->board;
        board->load(data);
        auto wires = board->graph["wires"].toArray();
        wires.append(QJsonArray{"r1.2", "uno.3V3"});
        wires.append(QJsonArray{"led.A", "sw.B"});
        wires.append(QJsonArray{"uno.5V", "led.K"});
        board->graph["wires"] = wires;
        board->routeWires();
        QImage surface(1920, 1080, QImage::Format_ARGB32_Premultiplied);
        QByteArray samples;
        if (replay) {
            QFile file;
            if (!file.open(stdin, QIODevice::ReadOnly))
                std::abort();
            samples = file.read(16385);
            if (samples.size() > 16384 ||
                QJsonDocument::fromJson(samples).object()["events"].toArray().isEmpty())
                std::abort();
        }
        QList<qint64> times;
        times.reserve(2000);
        QElapsedTimer duration;
        duration.start();
        while (duration.elapsed() < 30000) {
            QElapsedTimer frame;
            frame.start();
            auto seconds = duration.elapsed() / 1000.;
            surface.fill(QColor("#101824"));
            if (replay) {
                const auto events = QJsonDocument::fromJson(samples).object()["events"].toArray();
                bool high = false;
                for (auto v : events) {
                    auto row = v.toObject();
                    if (row["cycle"].toInt() <= std::fmod(seconds, 4.) * 16000000)
                        high = row["high"].toBool();
                }
                board->indicate({}, high);
            }
            QPainter p(&surface);
            p.translate(960 + 60 * std::sin(seconds), 540 + 60 * std::cos(seconds));
            double scale = 0.49 + 0.075 * std::sin(2 * seconds);
            p.scale(scale, scale);
            Board::drawGrid(p);
            for (int i = 0; i < 20; i++) {
                p.save();
                p.translate((i % 5) * 800 - 2000, (i / 5) * 410 - 820);
                board->draw(p);
                p.restore();
            }
            p.end();
            times.append(frame.nsecsElapsed() / 1000);
            const auto wait = 16667 - times.last();
            if (wait > 0)
                QThread::usleep(wait);
        }
        std::sort(times.begin(), times.end());
        report({{"event", mode},
                {"elapsed_ms", duration.elapsed()},
                {"frames", times.size()},
                {"p95_us", times[int(std::ceil(times.size() * .95)) - 1]}});
        QCoreApplication::exit(0);
    }
    void routing() {
        // One validated 100-part, 200-wire plan. The endpoints need not model a
        // working circuit; this exercises geometry, routing and drag updates.
        QJsonObject parts{{"uno", "Uno Rev3"}}, layout{{"uno", QJsonArray{-300, -300}}};
        for (int i = 1; i < 100; ++i) {
            const auto id = QString("s%1").arg(i);
            parts[id] = "Pushbutton";
            layout[id] = QJsonArray{((i - 1) % 10) * 180, ((i - 1) / 10) * 180};
        }
        QJsonArray wires;
        QSet<QString> seen;
        for (int n = 1; wires.size() < 200 && n < 20000; ++n) {
            const int a = 1 + n % 99, b = 1 + (n * 37) % 99;
            if (a == b)
                continue;
            const auto left = QString("s%1.%2").arg(a).arg(n % 2 ? "A" : "B");
            const auto right = QString("s%1.%2").arg(b).arg(n / 2 % 2 ? "A" : "B");
            const auto key = left < right ? left + "|" + right : right + "|" + left;
            if (seen.contains(key))
                continue;
            seen.insert(key);
            wires.append(QJsonArray{left, right});
        }
        const QJsonObject graph{{"version", 2}, {"parts", parts}, {"layout", layout}, {"wires", wires}};
        const auto data = wiring(QJsonDocument(graph).toJson(QJsonDocument::Compact));
        if (!data.contains("graph") || !data.value("error").toString().isEmpty())
            std::abort();
        auto board = w.circuit->board;
        QElapsedTimer timer;
        timer.start();
        board->load(data);
        const qint64 load_us = timer.nsecsElapsed() / 1000;
        timer.restart();
        board->routeWires();
        const qint64 route_us = timer.nsecsElapsed() / 1000;
        board->selection = {"s50"};
        board->dragging = "s50";
        board->dragCenter = board->shapes.value("s50").pose.map(QPointF());
        board->dragAngles = board->graph.value("rotations").toObject();
        board->beforeDrag = board->routes;
        board->moving = true;
        QList<qint64> drag;
        for (int step = 1; step <= 60; ++step) {
            board->delta = QPointF(step * 2, step);
            timer.restart();
            board->previewDrag();
            drag.append(timer.nsecsElapsed() / 1000);
        }
        std::sort(drag.begin(), drag.end());
        report({{"event", mode},
                {"parts", parts.size()},
                {"wires", wires.size()},
                {"load_us", load_us},
                {"route_us", route_us},
                {"drag_p95_us", drag[int(std::ceil(drag.size() * .95)) - 1]},
                {"drag_max_us", drag.last()}});
        QCoreApplication::exit(0);
    }
    void circuitAgent() {
        QFile file(QString(SIFLUX_ROOT) + "/fixtures/multi.json");
        if (!file.open(QIODevice::ReadOnly))
            std::abort();
        auto circuit = w.circuit;
        circuit->load(QJsonDocument::fromJson(file.readAll()).object());
        const auto graph = circuit->graph();
        const QByteArray delta = R"({"summary":"Move a to D4","sketch":"","parts":[],"remove":[],
            "disconnect":[{"a":"uno.D2","b":"a.A"}],"connect":[{"a":"a.A","b":"uno.D4"}]})";
        QList<qint64> context, proposal;
        int bytes = 0;
        for (int i = 0; i < 1000; ++i) {
            QElapsedTimer timer;
            timer.start();
            const auto facts = circuit->agentContext().toUtf8();
            context.append(timer.nsecsElapsed());
            bytes = facts.size();
            timer.start();
            const auto checked = proposeWiring(graph, delta);
            proposal.append(timer.nsecsElapsed());
            if (!facts.contains("uno.D2") || checked["design"]["interactive"]["inputs"]["a"]["pin"] != 4)
                std::abort();
        }
        std::sort(context.begin(), context.end());
        std::sort(proposal.begin(), proposal.end());
        report({{"event", mode},
                {"iterations", 1000},
                {"context_bytes", bytes},
                {"context_p95_us", context[949] / 1000.},
                {"proposal_p95_us", proposal[949] / 1000.}});
        QCoreApplication::exit(0);
    }
    void ready() {
        clock.start();
        report({{"event", "paint"},
                {"platform", qApp->platformName()},
                {"scale", w.devicePixelRatioF()},
                {"width", w.width()},
                {"height", w.height()}});
        if (mode == "circuit-agent")
            circuitAgent();
        else if (mode == "routing")
            routing();
        else if (mode == "canvas" || mode == "canvas-trace")
            canvas(mode == "canvas-trace");
        else if (mode == "idle")
            QTimer::singleShot(std::chrono::seconds(60), Qt::PreciseTimer, this, [this] {
                report({{"event", "idle"}, {"ms", clock.elapsed()}});
                QCoreApplication::exit(0);
            });
        else if (mode == "stress") {
            w.output->setCurrentWidget(w.monitor);
            w.monitor->start(true);
            sample.start(100);
        } else if (mode == "edit") {
            QJsonArray times;
            for (int i = 0; i < 600; ++i) {
                QElapsedTimer frame;
                frame.start();
                if (i % 2 == 0)
                    w.editor()->insertPlainText("x");
                else
                    w.editor()->textCursor().deletePreviousChar();
                qApp->processEvents();
                times.append(frame.nsecsElapsed() / 1000);
            }
            report({{"event", "edit"}, {"frame_us", times}});
            QCoreApplication::exit(0);
        } else
            QCoreApplication::exit(0);
    }
    void done() {
        if (w.monitor->active())
            return;
        report({{"event", "replay"},
                {"ms", clock.restart()},
                {"received", w.monitor->received},
                {"retained", w.monitor->retained()}});
        if (++n == 5)
            QCoreApplication::exit(0);
        else
            w.monitor->start(true);
    }
};
int main(int argc, char **argv) {
    QApplication app(argc, argv);
    app.setApplicationName("SiFlux");
    app.setStyle("Fusion");
    QTemporaryDir dir;
    if (!dir.isValid())
        return 1;
    Window w(dir.path());
    w.offerRecovery();
    Benchmark probe(w, app.arguments().value(1));
    w.show();
    return app.exec();
}
