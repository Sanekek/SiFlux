#include "codex.h"
#include "window.h"
#include <QAction>
#include <QApplication>
#include <QCheckBox>
#include <QClipboard>
#include <QColor>
#include <QCryptographicHash>
#include <QDialogButtonBox>
#include <QDir>
#include <QFile>
#include <QFileDialog>
#include <QHelpEvent>
#include <QInputDialog>
#include <QInputMethodEvent>
#include <QJsonArray>
#include <QJsonDocument>
#include <QLineEdit>
#include <QListWidget>
#include <QMenu>
#include <QMenuBar>
#include <QMessageBox>
#include <QProgressBar>
#include <QScreen>
#include <QSignalSpy>
#include <QSplitter>
#include <QTabBar>
#include <QTemporaryDir>
#include <QTest>
#include <QTextBlock>
#include <QTextEdit>
#include <QToolTip>
#include <cstdio>

#define CHECK(expr)                                                                                          \
    do {                                                                                                     \
        if (!(expr)) {                                                                                       \
            qFatal("Failed check at %d: %s", __LINE__, #expr);                                               \
        }                                                                                                    \
    } while (false)

template <class Fn> void denied(Fn fn) {
    try {
        fn();
    } catch (const QString &) {
        return;
    }
    qFatal("Operation unexpectedly succeeded");
}

void storage(const QString &root) {
    Book book(root);
    denied([&] { Book conflict(root); });
    denied([&] { book.open("../bad"); });
    denied([&] { Sketch::blank("CON"); });
    auto next = Sketch::blink("Pulse");
    CHECK(next.files.contains("timing.h"));
    CHECK(Sketch::blank("Empty").files.value(instructionsFile) == defaultInstructions());
    CHECK(!next.request(false).contains(instructionsFile));
    auto full = Sketch::blank("Full");
    for (int i = 0; i < 7; ++i)
        full.files[QString("tab%1.h").arg(i)] = "";
    book.save(full);
    CHECK(book.open("Full").files == full.files);
    full.files["extra.h"] = "";
    denied([&] { full.validate(); });
    auto invalidInstructions = next;
    invalidInstructions.files[instructionsFile] = QString(65537, 'x');
    denied([&] { invalidInstructions.validate(); });
    invalidInstructions.files.remove(instructionsFile);
    invalidInstructions.files["other.md"] = "";
    denied([&] { invalidInstructions.validate(); });
    next.files["lib.cpp"] = "// µ\r\n";
    book.save(next);
    CHECK(book.open(next.name).files == next.files);
    QFile invalidCircuit(root + "/Pulse/circuit.json");
    CHECK(invalidCircuit.open(QIODevice::WriteOnly));
    CHECK(invalidCircuit.write("example") == 7);
    invalidCircuit.close();
    denied([&] { book.open(next.name); });
    CHECK(invalidCircuit.remove());
    auto changed = next;
    changed.files["timing.h"] = "// new";
    changed.files[instructionsFile] = "Use Finnish.";
    book.recover(changed);
    CHECK(book.draft()->files == changed.files);
    next.files["timing.h"] = "// outside";
    book.save(next);
    denied([&] { book.save(changed); });
    CHECK(book.open(next.name).files == next.files);
    auto invalid = next;
    invalid.files["../x.h"] = "";
    denied([&] { book.save(invalid); });
    invalid = next;
    invalid.files["x.h"] = QString(65537, 'x');
    denied([&] { book.save(invalid); });
#ifdef Q_OS_UNIX
    const auto link = root + "/Pulse/timing.h";
    CHECK(QFile::remove(link));
    CHECK(QFile::link(root + "/Pulse/lib.cpp", link));
    denied([&] { book.open("Pulse"); });
    denied([&] { book.save(next); });
    CHECK(QFile::remove(link));
    CHECK(QFile::link(root + "/Pulse", root + "/Escape"));
    denied([&] { book.open("Escape"); });
    CHECK(QFile::remove(root + "/Escape"));
    CHECK(QFile::setPermissions(root, QFile::ReadOwner | QFile::ExeOwner));
    denied([&] { book.recover(next); });
    CHECK(QFile::setPermissions(root, QFile::ReadOwner | QFile::WriteOwner | QFile::ExeOwner));
#endif
}

Sketch fixture(const QString &name, const QString &base = "button") {
    QFile circuit(QString(SIFLUX_ROOT) + "/fixtures/" + base + ".json");
    QFile source(QString(SIFLUX_ROOT) + "/fixtures/" + base + ".ino");
    CHECK(circuit.open(QIODevice::ReadOnly) && source.open(QIODevice::ReadOnly));
    auto sketch = Sketch::blank(name);
    sketch.files = QJsonObject{{sketch.main(), QString::fromUtf8(source.readAll())}};
    sketch.circuit = QJsonDocument::fromJson(circuit.readAll()).object();
    sketch.validate();
    return sketch;
}

struct Workflow {
#ifdef Q_OS_LINUX
    static void codexCli() {
        CodexPanel panel;
        auto &client = panel.client;
        // Only exercise local CLI metadata, never send a message.
        client.setWorkingDirectory("/tmp");
        client.setArguments({"--version"});
        client.start();
        CHECK(client.waitForFinished(5000));
        CHECK(panel.history->toPlainText().startsWith("codex-cli "));
        client.setProgram("/usr/bin/true");
        client.start();
        CHECK(!client.waitForStarted(5000));
        CHECK(client.error() == QProcess::FailedToStart);
    }

    static void chat(const QString &root) {
        Window window(root + "/Shared sketch µ");
        window.show();
        CHECK(window.agent->isVisible() && window.agentToggle->isChecked());
        auto &panel = *window.agent;
        panel.mode->setCurrentIndex(0);
        auto &client = panel.client;
        client.setChildProcessModifier({});
        QFile script(root + "/Fake Codex µ");
        client.setProgram(script.fileName());
        auto ask = [&](const QString &text) {
            panel.input->setPlainText(text);
            CHECK(panel.send->isEnabled());
            panel.send->click();
            CHECK(QTest::qWaitFor([&] { return !panel.directory; }, 3000));
        };
        ask("Missing");
        CHECK(panel.state->text().contains("Cannot start") && panel.input->toPlainText() == "Missing");
        CHECK(script.open(QIODevice::WriteOnly));
        script.write(R"(#!/bin/sh
if [ "$1" = --version ]; then
    if [ -f "$0.old" ]; then echo 'codex-cli 0.177.2'; exit; fi
    if [ -f "$0.unknown" ]; then echo 'codex-cli development'; exit; fi
    printf 'codex-cli 0.178.0\r\n'; exit
fi
if [ "$1" = app-server ]; then
    [ "$2" = --stdio ] || exit 7
    read -r init
    case "$init" in *initialize*siflux*) ;; *) exit 8 ;; esac
    echo '{"id":1,"result":{}}'
    read -r ready
    read -r limits
    case "$ready $limits" in *initialized*account/rateLimits/read*) ;; *) exit 9 ;; esac
    if [ -f "$0.denied" ]; then
        echo '{"id":2,"error":{"message":"private detail"}}'
        exit
    fi
    echo '{"id":2,"result":{"rateLimits":{"primary":{"usedPercent":35,"windowDurationMins":300,"resetsAt":1900000000},"secondary":{"usedPercent":7,"windowDurationMins":10080}}}}'
    if read -r extra; then exit 10; fi
    exit 0
fi
[ "$1" = exec ] && [ "$PWD" != /tmp ] || exit 1
case "$*" in
 *"--json"*"--ignore-user-config"*"--sandbox read-only"*"--disable shell_tool"*" -") ;;
 *) exit 2 ;;
esac
digest=$(tee request | sha256sum | cut -d' ' -f1)
text=$(cat request)
case "$text" in
 *"Proposal base: Circuit wiring"*)
    case "$*" in *"--output-schema "*"/edit.json -"*) ;; *) exit 11 ;; esac
    python3 -c '
import json
schema=json.load(open("edit.json"))
assert set(schema["required"]) == {"summary","sketch","parts","remove","connect","disconnect"}
text=open("request").read()
assert "follow-up question" in text and "INPUT_PULLUP" in text
reply=dict(summary="What should happen on a press?", sketch="", parts=[], remove=[], disconnect=[], connect=[])
if "KitRepair" in text:
    reply.update(summary="Restore D2", connect=[dict(a="uno.D2",b="sw.A")])
elif "Replace the button" in text:
    reply.update(summary="Replace the pushbutton with a switch and adjust R1",
        parts=[dict(id="toggle",kind="Switch",x=520,y=50,rotation=0,value=""),
               dict(id="r1",kind="Resistor",x=360,y=286,rotation=0,value="470")],
        remove=["sw"],connect=[dict(a="uno.D2",b="toggle.A"),dict(a="toggle.B",b="uno.GND"),
                               dict(a="r2.2",b="toggle.A")])
elif "BadPin" in text:
    reply.update(connect=[dict(a="uno.D99",b="uno.GND")])
elif "AddChannel" in text:
    reply.update(summary="Add D7 button", parts=[dict(id="sw",kind="Pushbutton",x=310,y=150,rotation=0,value="")],
        connect=[dict(a="uno.D7",b="sw.A"),dict(a="sw.B",b="uno.GND")],
        sketch="void setup(){ pinMode(7, INPUT_PULLUP); }\r\nvoid loop(){ digitalRead(7); }\r\n")
elif "SketchOnly" in text:
    assert "What should happen on a press?" in text
    reply.update(summary="Write sketch", sketch="void setup(){}\nvoid loop(){}\n")
print(json.dumps(reply))
' || exit 14 ;;
 *ExplainCurrent*)
    case "$text" in *"int value = 2;"*) ;; *) exit 13 ;; esac
    echo '{"summary":"The value is two.","target":0,"replacement":""}' ;;
 *MakeSomethingFun*)
    case "$*" in *"--output-schema "*"/edit.json -"*) ;; *) exit 11 ;; esac
    python3 -c 'import json; assert json.load(open("edit.json"))["properties"]["target"]["enum"] == [0,1]' || exit 12
    echo '{"summary":"Update value","target":1,"replacement":"// µ\nint value = 2;\n"}' ;;
 *EvidenceOnly*) echo "$digest" ;;
 *CheckFlags*) case "$*" in *"--model gpt-6.2-sol"*'model_reasoning_effort="high"'*) echo matched ;; *) exit 6 ;; esac ;;
 *BadStream*) echo '{"type":"item.completed","item":{"type":"agent_message","text":"partial"}}'; cat answer; exit ;;
 *SiFlux*"No board"*"Code view"*WhereAmI*) echo 'context ok' ;;
 *WrongTarget*) echo '{"summary":"Wrong","target":2,"replacement":"2"}' ;;
 *BadCode*) printf '%s\n' '{"summary":"Bad","target":1,"replacement":"\u0000"}' ;;
 *Malformed*) echo '{"summary":' ;;
 *EditValue*"Change rejected."*Outcome*) echo 'rejection seen' ;;
 *"Applied to"*Outcome*) echo 'acceptance seen' ;;
 *EditValue*) echo '{"summary":"Update value","target":1,"replacement":"2"}' ;;
 *EditTab*) printf '%s\n' '```json' '{"summary":"Update tab","target":1,"replacement":"// µ\r\nint value = 2;\r\n"}' '```' ;;
 *CheckCode*NextQuestion*Sketch*) exit 5 ;;
 *CheckCode*NextQuestion*) echo 'no attachment' ;;
 *CheckCode*) echo "$digest" ;;
 *Cancel*) sleep 20 & wait ;;
 *Fail*) echo 'private details' >&2; exit 3 ;;
 *Flood*) head -c 270000 /dev/zero | tr '\000' x ;;
 *Hello*µ*Follow*) echo 'second' ;;
 *Hello*) echo '<b>µ</b>' ;;
 *) exit 4 ;;
esac >answer
python3 -c '
import json
print(json.dumps(dict(type="item.completed",item=dict(type="agent_message",text=open("answer").read().rstrip("\n")))))
print(json.dumps(dict(type="turn.completed",usage=dict(input_tokens=101,cached_input_tokens=10,output_tokens=22))))
'
)");
        script.close();
        CHECK(script.setPermissions(QFile::ReadOwner | QFile::ExeOwner));
        CHECK(panel.includeFile->isVisible() && panel.includeFile->isChecked());
        auto active = window.editor();
        const QString unsaved = "// µ\nint value = 1;\n";
        active->setPlainText(unsaved);
        CHECK(active->find("1"));
        panel.input->setPlainText("MakeSomethingFun");
        panel.model->setCurrentIndex(3);
        CHECK(panel.meter->maximum() == 500000 && panel.meter->format().contains("/ 500K tokens"));
        const auto contextSize = panel.meter->value();
        QTest::keyClick(panel.input, Qt::Key_Return);
        CHECK((panel.prompt.size() + 3) / 4 == contextSize && panel.prompt.contains(unsaved.toUtf8()));
        CHECK(QTest::qWaitFor([&] { return !panel.directory; }, 3000));
        CHECK(active->toPlainText() == "// µ\nint value = 2;\n" && window.dirty);
        CHECK(panel.state->text().endsWith("Unsaved") && !panel.review->isVisible());
        ask("ExplainCurrent");
        CHECK(panel.history->toPlainText().endsWith("The value is two."));
        active->undo();
        CHECK(active->toPlainText() == unsaved);
        panel.reset();
        panel.input->setPlainText("MakeSomethingFun");
        panel.send->click();
        active->insertPlainText("newer");
        CHECK(QTest::qWaitFor([&] { return !panel.directory; }, 3000));
        CHECK(active->toPlainText().contains("newer") && panel.state->text().contains("changed"));
        panel.reset();
        active->setPlainText("wifi_password = 123;");
        ask("Hello");
        CHECK(!panel.requests && panel.state->text().contains("credential"));
        active->setPlainText(QString(65536, 'x'));
        panel.input->setPlainText("MakeSomethingFun");
        panel.send->click();
        CHECK(panel.prompt.size() > 65536);
        CHECK(QTest::qWaitFor([&] { return !panel.directory; }, 3000));
        CHECK(active->toPlainText().contains("value = 2"));
        panel.model->setCurrentIndex(1);
        CHECK(panel.meter->maximum() == 272000 && panel.meter->format().contains("/ 272K tokens"));
        panel.model->setCurrentIndex(2);
        CHECK(panel.meter->maximum() == 500000);
        panel.model->setCurrentIndex(0);
        CHECK(panel.meter->format().contains("Codex chooses"));
        panel.includeFile->click();
        panel.reset();
        panel.input->setFocus();
        QTest::keyClick(panel.input, Qt::Key_Return, Qt::ShiftModifier);
        CHECK(panel.input->toPlainText().contains('\n') && !panel.directory);
        panel.input->setPlainText("Hello");
        QTest::keyClick(panel.input, Qt::Key_Return);
        CHECK(QTest::qWaitFor([&] { return !panel.directory; }, 3000));
        CHECK(panel.history->toPlainText() == "Hello\n\nDefault model · Default\n<b>µ</b>");
        CHECK(!panel.history->toPlainText().contains("You"));
        CHECK(panel.input->toPlainText().isEmpty() && !panel.send->isEnabled());
        CHECK(panel.tokens == 123 && panel.requests == 1 && panel.lastUsage.contains("10 cached"));
        CodexPanel legacy;
        legacy.restoreChats(
            R"({"messages":[[0,"Older question"],[1,"Older answer"]],"draft":"","usage":"","requests":1,"tokens":2})"
            "\n");
        legacy.switchSession(0);
        CHECK(legacy.history->toPlainText().endsWith("Model unavailable\nOlder answer"));
        panel.model->setCurrentIndex(1);
        CHECK(panel.meter->value() > 0 && panel.meter->maximum() == 272000);
        panel.input->setPlainText("Follow");
        const auto size = panel.meter->value();
        panel.send->click();
        CHECK((panel.prompt.size() + 3) / 4 == size && !panel.clear->isEnabled() &&
              !panel.model->isEnabled());
        CHECK(QTest::qWaitFor([&] { return !panel.directory; }, 3000));
        CHECK(panel.history->toPlainText().endsWith("second"));
        const auto saved = panel.history->toPlainText();
        CHECK(panel.history->document()->firstBlock().blockFormat().leftMargin() >
              panel.history->document()->findBlockByNumber(3).blockFormat().leftMargin());
        ask("Fail");
        CHECK(panel.state->text().contains("failed") && !panel.state->text().contains("private"));
        ask("Flood");
        CHECK(panel.state->text().contains("discarded"));
        panel.input->setPlainText(QString(8193, 'x'));
        CHECK(panel.history->toPlainText() == saved);
        panel.clear->click();
        CHECK(panel.history->toPlainText().isEmpty() && panel.input->toPlainText().isEmpty());
        CHECK(panel.tokens == 0 && panel.requests == 0);
        CHECK(panel.recent->count() == 1 && panel.recent->isVisible());
        panel.search->setText("missing");
        CHECK(panel.recent->item(0)->isHidden());
        panel.search->setText("hello");
        CHECK(!panel.recent->item(0)->isHidden());
        panel.recent->setCurrentRow(0);
        panel.recent->setFocus();
        QTest::keyClick(panel.recent, Qt::Key_Return);
        CHECK(panel.history->toPlainText() == saved && panel.input->toPlainText().size() == 8193);
        CHECK(panel.requests == 4 && panel.tokens == 246);
        panel.clear->click();
        panel.model->setCurrentIndex(2);
        panel.effort->setCurrentIndex(3);
        ask("CheckFlags");
        CHECK(panel.history->toPlainText().endsWith("gpt-6.2-sol · high\nmatched"));
        auto effortLabel = panel.history->document()->find("high");
        CHECK(!effortLabel.isNull() && effortLabel.charFormat().foreground().color() == QColor("#737981"));
        panel.model->setCurrentIndex(0);
        panel.effort->setCurrentIndex(0);
        const auto savedChat = panel.history->toPlainText();
        QFile oldVersion(script.fileName() + ".old");
        CHECK(oldVersion.open(QIODevice::WriteOnly));
        oldVersion.close();
        ask("Hello");
        CHECK(panel.state->text().contains("0.177.3 or newer") && panel.input->toPlainText() == "Hello" &&
              panel.history->toPlainText() == savedChat && panel.requests == 1);
        CHECK(oldVersion.remove());
        QFile unknownVersion(script.fileName() + ".unknown");
        CHECK(unknownVersion.open(QIODevice::WriteOnly));
        unknownVersion.close();
        ask("Hello");
        CHECK(panel.state->text().contains("Cannot verify") && panel.input->toPlainText() == "Hello" &&
              panel.history->toPlainText() == savedChat);
        CHECK(unknownVersion.remove());
        panel.input->setPlainText("private draft");
        CHECK(panel.meter->toolTip().contains("101 input") &&
              panel.meter->toolTip().contains("123 reported tokens"));
        CHECK(panel.limit5h->isVisible() && panel.limit7d->isVisible());
        CHECK(!panel.limit5h->isAvailable() && !panel.limit7d->isAvailable());
        CHECK(panel.limit5h->toolTip().contains("Unavailable") &&
              panel.limit7d->toolTip().contains("Unavailable"));
        CHECK(panel.title->geometry().right() < panel.limit5h->geometry().left() &&
              panel.limit5h->geometry().right() < panel.limit7d->geometry().left() &&
              panel.limit7d->geometry().right() < panel.clear->geometry().left() &&
              panel.clear->geometry().right() <= panel.width());
        panel.refreshQuota->trigger();
        CHECK(QTest::qWaitFor([&] { return !panel.directory; }, 3000));
        CHECK(panel.quota.contains("5h · 35% used") && panel.quota.contains("7d · 7% used"));
        CHECK(panel.limit5h->isAvailable() && panel.limit7d->isAvailable());
        CHECK(panel.limit5h->leftPercent() == 65 && panel.limit7d->leftPercent() == 93);
        CHECK(panel.limit5h->toolTip().contains("65% left") &&
              panel.limit5h->toolTip().contains("35% used") && panel.limit5h->toolTip().contains("Resets "));
        CHECK(panel.limit7d->toolTip().contains("93% left") && panel.limit7d->toolTip().contains("7% used") &&
              panel.limit7d->toolTip().contains("Reset time unavailable"));
        const auto color5h = panel.limit5h->fillColor(), color7d = panel.limit7d->fillColor();
        CHECK(color7d.green() > color7d.red() && color5h != color7d && color5h.red() > color7d.red());
        LimitBar sample("5h", "5h limit");
        CHECK(sample.sizeHint().width() >= sample.minimumSizeHint().width() + 34 &&
              sample.maximumWidth() >= sample.sizeHint().width());
        const auto now = QDateTime::currentDateTime();
        sample.setLimit(true, 0, now.toSecsSinceEpoch() + 5400, "5h", now);
        CHECK(sample.fillColor().green() > sample.fillColor().red() && sample.toolTip().contains("in 1h"));
        sample.setLimit(true, 50, 0, "5h", now);
        CHECK(sample.fillColor().red() > sample.fillColor().blue() &&
              sample.fillColor().green() > sample.fillColor().blue());
        sample.setLimit(true, 100, 0, "5h", now);
        CHECK(sample.fillColor().red() > sample.fillColor().green() &&
              sample.fillColor().red() > sample.fillColor().blue() && sample.leftPercent() == 0);
        CHECK(panel.history->toPlainText() == savedChat && panel.input->toPlainText() == "private draft");
        CHECK(panel.requests == 1 && panel.tokens == 123);
        QTest::mouseClick(panel.limit5h, Qt::LeftButton);
        CHECK(QTest::qWaitFor([&] { return !panel.directory; }, 3000));
        CHECK(panel.limit5h->isAvailable() && panel.limit7d->isAvailable());
        QFile denyLimits(script.fileName() + ".denied");
        CHECK(denyLimits.open(QIODevice::WriteOnly));
        denyLimits.close();
        panel.launch(true);
        CHECK(QTest::qWaitFor([&] { return !panel.directory; }, 3000));
        CHECK(panel.quota.isEmpty() && panel.state->text().contains("unavailable") &&
              !panel.state->text().contains("private"));
        CHECK(!panel.limit5h->isAvailable() && !panel.limit7d->isAvailable());
        CHECK(panel.requests == 1 && panel.tokens == 123);
        panel.reset();
        panel.requests = 20;
        ask("Hello");
        CHECK(panel.requests == 21 && panel.history->toPlainText().endsWith("<b>µ</b>"));
        panel.reset();
        CHECK(panel.recent->count() == 0);
        for (int i = 0; i < 34; ++i) {
            panel.input->setPlainText(QString("Draft %1").arg(i));
            panel.clear->click();
        }
        CHECK(panel.recent->count() == 20 && panel.recent->item(19)->text().startsWith("Draft 14\n"));
        panel.recent->setFocus();
        panel.recent->setCurrentRow(0);
        QTest::keyClick(panel.recent, Qt::Key_Delete);
        CHECK(panel.sessions.size() == 19 && panel.recent->count() == 19);
        panel.input->setPlainText(QString(65537, 'x'));
        panel.clear->click();
        CHECK(panel.sessions.size() == 20 && panel.sessions.first().draft.size() == 65537);
        panel.reset();
        ask("BadStream");
        CHECK(panel.history->toPlainText().isEmpty() && panel.tokens == 0 &&
              panel.input->toPlainText() == "BadStream");
        panel.reset();
        auto source = window.editor();
        source->setPlainText("unselected\r\nint µ;\r\nint x;\r\nwifi_password = 123;");
        CHECK(source->find("int µ;"));
        auto cursor = source->textCursor();
        cursor.movePosition(QTextCursor::NextBlock, QTextCursor::KeepAnchor);
        cursor.movePosition(QTextCursor::EndOfBlock, QTextCursor::KeepAnchor);
        source->setTextCursor(cursor);
        window.add("math.h", "int sum();");
        window.add("private.h", "// /home/example/private");
        window.add("large.cpp", QString(17000, QChar(0x00b5)));
        window.tabs->setCurrentWidget(source);
        panel.input->setPlainText("CheckCode");
        QSignalSpy starts(&client, &QProcess::started);
        QString expected;
        auto review = [&](bool accept) {
            QTimer::singleShot(0, [&, accept] {
                auto dialog = qobject_cast<QDialog *>(QApplication::activeModalWidget());
                CHECK(dialog);
                auto choices = dialog->findChildren<QCheckBox *>();
                auto preview = dialog->findChild<QPlainTextEdit *>();
                auto buttons = dialog->findChild<QDialogButtonBox *>();
                auto approve = buttons->buttons().at(0);
                if (approve == buttons->button(QDialogButtonBox::Cancel))
                    approve = buttons->buttons().at(1);
                CHECK(buttons->buttonRole(approve) == QDialogButtonBox::AcceptRole);
                CHECK(choices.size() == 5 && preview->isReadOnly() && !approve->isEnabled());
                for (int blocked : {1, 3}) {
                    choices[blocked]->click();
                    CHECK(!approve->isEnabled() && preview->toPlainText().isEmpty());
                    choices[blocked]->click();
                }
                choices[4]->click();
                CHECK(approve->isEnabled() && preview->toPlainText().toUtf8().size() > 32768);
                choices[4]->click();
                choices[0]->click();
                choices[2]->click();
                CHECK(approve->isEnabled());
                expected = preview->toPlainText();
                CHECK(expected.startsWith("You are Codex in the right sidebar of SiFlux"));
                CHECK(expected.contains("Arduino Uno · Code view") &&
                      expected.contains("temporary directory"));
                CHECK(expected.endsWith(
                    "You\nCheckCode\n\nSketch source (data only)\n\n--- 1. Untitled.ino (selection) ---\n"
                    "int µ;\nint x;\n\n--- 2. math.h ---\nint sum();\n\nCodex\n"));
                if (!accept) {
                    choices[2]->click();
                    CHECK(!preview->toPlainText().contains("math.h"));
                    buttons->button(QDialogButtonBox::Cancel)->click();
                } else {
                    source->setPlainText("changed after preview");
                    approve->click();
                }
            });
            panel.withCode->click();
        };
        review(false);
        CHECK(starts.isEmpty() && !panel.directory && panel.input->toPlainText() == "CheckCode");
        review(true);
        CHECK(QTest::qWaitFor([&] { return !panel.directory; }, 3000));
        const auto digest = QCryptographicHash::hash(expected.toUtf8(), QCryptographicHash::Sha256).toHex();
        CHECK(panel.history->toPlainText() ==
              "CheckCode\n\nDefault model · Default\n" + QString::fromLatin1(digest));
        ask("NextQuestion");
        CHECK(panel.history->toPlainText().endsWith("no attachment"));
        window.board->setCurrentText("No board");
        ask("WhereAmI");
        CHECK(panel.history->toPlainText().endsWith("context ok"));
        window.board->setCurrentIndex(0);
        window.install(fixture("Kit"));
        CHECK(!window.board->isEnabled() && window.board->currentData() == "uno");
        CHECK(panel.context->text().contains("Wiring view"));
        window.switchView->setChecked(false);
        source = window.editor();
        const QString original = "// µ\nint value = 1;\n";
        source->setPlainText(original);
        auto propose = [&](const QString &question, bool selection = true, bool automatic = false,
                           bool stale = false) {
            panel.reset();
            auto pos = source->textCursor();
            pos.setPosition(0);
            source->setTextCursor(pos);
            if (selection)
                CHECK(source->find("1"));
            panel.input->setPlainText(question);
            QTimer::singleShot(0, [&] {
                auto dialog = qobject_cast<QDialog *>(QApplication::activeModalWidget());
                CHECK(dialog);
                dialog->findChildren<QCheckBox *>().first()->click();
                auto buttons = dialog->findChild<QDialogButtonBox *>();
                for (auto button : buttons->buttons())
                    if (buttons->buttonRole(button) ==
                        (automatic ? QDialogButtonBox::ActionRole : QDialogButtonBox::AcceptRole)) {
                        CHECK(button->isEnabled());
                        if (automatic) {
                            CHECK(button->text().contains("allow one edit"));
                            dialog->findChildren<QCheckBox *>()[1]->click();
                            CHECK(!button->isEnabled());
                            dialog->findChildren<QCheckBox *>()[1]->click();
                        }
                        if (stale)
                            source->appendPlainText("latest");
                        button->click();
                        return;
                    }
                CHECK(false);
            });
            panel.withCode->click();
            CHECK(QTest::qWaitFor([&] { return !panel.directory; }, 3000));
        };
        auto decide = [&](bool accept, bool mutate = false) {
            CHECK(panel.review->isVisible() && !panel.send->isEnabled());
            QTimer::singleShot(0, [&, accept, mutate] {
                auto dialog = qobject_cast<QDialog *>(QApplication::activeModalWidget());
                CHECK(dialog);
                auto diff = dialog->findChild<QPlainTextEdit *>();
                CHECK(diff->isReadOnly() &&
                      diff->toPlainText().contains("- int value = 1;\n+ int value = 2;"));
                if (mutate)
                    source->appendPlainText("newer");
                for (auto button : dialog->findChildren<QPushButton *>())
                    if (button->text() ==
                        (accept ? (panel.writing ? "Accept and save" : "Accept") : "Reject")) {
                        CHECK(button->isDefault() == !accept);
                        if (accept && panel.writing && window.document.revision.isEmpty())
                            Workflow::dialog("Fun");
                        button->click();
                        return;
                    }
                CHECK(false);
            });
            panel.review->click();
            CHECK(!panel.review->isVisible() && panel.attached.isEmpty());
        };
        propose("EditValue", true, true);
        CHECK(!panel.review->isVisible() && source->toPlainText() == "// µ\nint value = 2;\n");
        CHECK(panel.history->toPlainText().contains("Auto applied") && panel.attached.isEmpty());
        source->undo();
        CHECK(source->toPlainText() == original);
        propose("EditValue", true, true, true);
        CHECK(source->toPlainText().endsWith("latest") && panel.state->text().contains("changed"));
        source->setPlainText(original);
        propose("WrongTarget", true, true);
        CHECK(source->toPlainText() == original && !panel.review->isVisible());
        for (auto bad : {"WrongTarget", "BadCode", "Malformed"}) {
            propose(bad);
            CHECK(!panel.review->isVisible() && panel.state->text().contains("Invalid"));
            CHECK(source->toPlainText() == original);
        }
        ask("EditValue");
        CHECK(!panel.review->isVisible());
        propose("EditValue");
        CHECK(panel.history->toPlainText().endsWith("Update value"));
        decide(false);
        ask("Outcome");
        CHECK(panel.history->toPlainText().endsWith("rejection seen"));
        CHECK(source->toPlainText() == original);
        propose("EditValue");
        decide(true, true);
        CHECK(source->toPlainText().endsWith("newer") && panel.state->text().contains("changed"));
        source->setPlainText(original);
        propose("EditValue");
        source->insertPlainText("1");
        panel.review->click();
        CHECK(!panel.review->isVisible() && panel.state->text().contains("changed"));
        for (bool selection : {true, false}) {
            propose(selection ? "EditValue" : "EditTab", selection);
            decide(true);
            ask("Outcome");
            CHECK(panel.history->toPlainText().endsWith("acceptance seen"));
            CHECK(source->toPlainText() == "// µ\nint value = 2;\n" && window.dirty);
            source->undo();
            CHECK(source->toPlainText() == original);
        }
        propose("EditValue");
        window.install(Sketch::blank("Other"));
        CHECK(!panel.review->isVisible() && panel.attached.isEmpty() &&
              panel.history->toPlainText().isEmpty());
        panel.clear->click();
        auto savedSketch = fixture("Robot");
        savedSketch.files.insert("Robot.ino", original);
        savedSketch.files.insert("extra.h", "// original");
        window.book.save(savedSketch);
        window.install(window.book.open("Robot"));
        source = window.editor();
        window.openFile("extra.h");
        window.tabs->setCurrentWidget(source);
        window.switchView->setChecked(true);
        auto other = static_cast<Source *>(window.tabs->widget(1));
        other->setPlainText("// unrelated unsaved change");
        CHECK(!panel.includeFile->isVisible() && !panel.activeSource());
        window.switchView->setChecked(false);
        panel.includeFile->click();
        CHECK(panel.includeFile->text().contains("Robot.ino"));
        panel.input->setPlainText("MakeSomethingFun");
        panel.send->click();
        CHECK(panel.prompt.contains("Robot.ino") && !panel.prompt.contains("extra.h") &&
              !panel.prompt.contains("unrelated unsaved change"));
        window.tabs->setCurrentWidget(other);
        CHECK(QTest::qWaitFor([&] { return !panel.directory; }, 3000));
        CHECK(window.editor() == other && other->toPlainText() == "// unrelated unsaved change");
        CHECK(panel.includeFile->text().contains("extra.h"));
        CHECK(source->toPlainText().contains("value = 2") &&
              window.book.open("Robot").files == savedSketch.files);
        source->undo();
        CHECK(source->toPlainText() == original);
        window.tabs->setCurrentWidget(source);
        panel.includeFile->click();
        window.switchView->setChecked(true);
        panel.reset();
        window.simulated = false;
        window.built = window.snapshot().request(false);
        window.logs->setPlainText("<sketch>/Robot.ino:2: error: example");
        window.measuredInput = savedSketch.request(true);
        window.last = {{"verdict", "fail"}, {"uart", QJsonArray{80, 65, 83, 83}}, {"backend", "simavr mock"}};
        panel.input->setPlainText("EvidenceOnly");
        QTimer::singleShot(0, [&] {
            auto dialog = qobject_cast<QDialog *>(QApplication::activeModalWidget());
            CHECK(dialog);
            auto preview = dialog->findChild<QPlainTextEdit *>();
            auto choices = dialog->findChildren<QCheckBox *>();
            CHECK(choices.size() == 6);
            for (auto check : choices) {
                CHECK(!check->isChecked());
                if (check->text() == "Simulation result") {
                    check->click();
                    CHECK(!preview->toPlainText().contains("PASS"));
                }
            }
            for (auto check : choices)
                if (!check->isChecked() && !check->text().contains('.'))
                    check->click();
            expected = preview->toPlainText();
            for (auto button : dialog->findChildren<QPushButton *>())
                if (button->text().contains("allow one edit"))
                    CHECK(!button->isEnabled());
            CHECK(expected.contains("Read-only: Circuit wiring") && expected.contains("error: example"));
            CHECK(expected.contains("Previous snapshot") && expected.contains("Current snapshot"));
            CHECK(expected.contains("simavr mock") && expected.contains("PASS") &&
                  !expected.contains("int value"));
            for (auto button : dialog->findChildren<QPushButton *>())
                if (button->text() == "Send to Codex") {
                    CHECK(button->isEnabled());
                    button->click();
                    return;
                }
            CHECK(false);
        });
        panel.withCode->click();
        CHECK(QTest::qWaitFor([&] { return !panel.directory; }, 3000));
        CHECK(panel.history->toPlainText().endsWith(QString::fromLatin1(
            QCryptographicHash::hash(expected.toUtf8(), QCryptographicHash::Sha256).toHex())));
        auto direct = [&](bool automatic) {
            panel.reset();
            panel.input->setPlainText("MakeSomethingFun");
            QTimer::singleShot(0, [&, automatic] {
                auto dialog = qobject_cast<QDialog *>(QApplication::activeModalWidget());
                CHECK(dialog);
                auto preview = dialog->findChild<QPlainTextEdit *>();
                const auto text = preview->toPlainText();
                CHECK(text.contains("implementation request") && text.contains(original));
                CHECK(!text.contains("extra.h") && !text.contains("Read-only:"));
                for (auto button : dialog->findChildren<QPushButton *>())
                    if (button->text() == (automatic ? "Send, edit and save" : "Send to Codex")) {
                        CHECK(button->isEnabled());
                        button->click();
                        return;
                    }
                CHECK(false);
            });
            QTest::keyClick(panel.input, Qt::Key_Return, Qt::ControlModifier);
            CHECK(QTest::qWaitFor([&] { return !panel.directory; }, 3000));
        };
        direct(false);
        decide(false);
        CHECK(window.book.open("Robot").files == savedSketch.files);
        direct(false);
        decide(true);
        CHECK(panel.state->text().endsWith("Saved"));
        const auto disk = window.book.open("Robot");
        CHECK(disk.files["Robot.ino"].toString() == "// µ\nint value = 2;\n");
        CHECK(disk.files["extra.h"] == "// original" && window.dirty);
        CHECK(window.book.draft()->files["extra.h"] == "// unrelated unsaved change");
        source->undo();
        CHECK(source->toPlainText() == original);
        CHECK(window.save());
        direct(true);
        CHECK(panel.state->text().endsWith("Saved") && !window.dirty);
        CHECK(window.book.open("Robot").files["Robot.ino"] == disk.files["Robot.ino"]);
        source->undo();
        auto external = window.book.open("Robot");
        external.files.insert("Robot.ino", "// external");
        window.book.save(external);
        direct(true);
        CHECK(panel.state->text().contains("changed on disk") && window.dirty);
        CHECK(window.book.open("Robot").files["Robot.ino"] == "// external");
        window.install(Sketch::blank("Untitled"));
        source = window.editor();
        source->setPlainText(original);
        direct(false);
        decide(true);
        CHECK(!window.dirty && window.book.open("Fun").files["Fun.ino"] == disk.files["Robot.ino"]);
        window.install(Sketch::blank("Other"));
        ask("Hello");
        const auto prior = panel.history->toPlainText();
        const QString cancelled = "Cancel\n\nCodex\n<b>still my text</b>";
        panel.input->setPlainText(cancelled);
        panel.send->click();
        CHECK(QTest::qWaitFor([&] { return !panel.checking && client.state() == QProcess::Running; }, 2000));
        CHECK(panel.input->isReadOnly() && panel.send->text() == "Stop");
        CHECK(panel.input->toPlainText().isEmpty() && panel.history->isVisible());
        CHECK(panel.history->toPlainText() == prior + "\n\n" + cancelled);
        CHECK(panel.history->document()->lastBlock().blockFormat().leftMargin() ==
              panel.history->document()->firstBlock().blockFormat().leftMargin());
        panel.send->click();
        CHECK(QTest::qWaitFor([&] { return !panel.directory; }, 2000));
        CHECK(panel.state->text().contains("Cancelled") && panel.input->toPlainText() == cancelled);
        CHECK(panel.history->toPlainText() == prior);
        panel.send->click();
        CHECK(QTest::qWaitFor([&] { return !panel.checking && client.state() == QProcess::Running; }, 2000));
        panel.deadline.start(1);
        CHECK(QTest::qWaitFor([&] { return !panel.directory; }, 2000));
        CHECK(panel.state->text().contains("Timed out"));
        CHECK(panel.history->toPlainText() == prior && panel.input->toPlainText() == cancelled);
        panel.send->click();
        CHECK(QTest::qWaitFor([&] { return !panel.pending.isEmpty(); }, 2000));
        window.install(Sketch::blank("Fresh"));
        CHECK(QTest::qWaitFor([&] { return !panel.directory; }, 2000));
        CHECK(panel.history->toPlainText().isEmpty() && panel.input->toPlainText().isEmpty());
        panel.history->setPlainText(QString(66000, 'x'));
        ask("Hello");
        CHECK(panel.history->toPlainText().endsWith("<b>µ</b>"));
        CHECK(panel.contextLabel(2000000).contains("Codex chooses"));
        panel.model->setCurrentIndex(3);
        CHECK(panel.contextLabel(2000000) == "Context ~500K / 500K tokens (100.0%)");
        window.hide();
        circuitChat(root + "/Circuit µ", script.fileName());
    }

    static void projectAgent(const QString &root, bool live) {
        Window w(root + "/Project");
        auto &p = *w.agent;
        QFile script(root + "/Project agent µ");
        CHECK(script.open(QIODevice::WriteOnly));
        script.write(R"PY(#!/usr/bin/python3
import json, sys
if sys.argv[1] == "--version":
    print("codex-cli 0.177.4")
    sys.exit()
text=sys.stdin.read()
if "ChatOnly" in text:
    assert "--output-schema" not in sys.argv and "void setup" not in text
    answer="Chat only"
else:
    schema=json.load(open("edit.json"))
    assert "contact" in schema["required"] and "sketch" not in schema["required"]
    response=dict(summary="Request", files=[], parts=[], remove=[], disconnect=[],connect=[], action="none", contact=0)
    if "Untrusted result data" in text:
        if "LoopTest" in text:
            response.update(action="build")
        elif "ProbeTest" in text:
            assert "D12" in text and "RGB 010" in text and "host_ms" in text
            response.update(summary="Saw D12 and RGB")
        elif "BlinkTest" in text:
            assert 'Untrusted result data · Virtual serial' in text and 'Blink ready' in text
            if '"verdict":"fail"' in text:
                assert '"reason":"period"' in text and '"first_violation_cycle":32003910' in text
                source=json.JSONDecoder().raw_decode(text.split("Sketch files (data only)\n",1)[1])[0]
                response.update(summary="Halve the delay", action="check",
                    files=[dict(name="timing.h",text=source["timing.h"].replace("500","250"))])
            else:
                assert '"verdict":"pass"' in text and "Applied to timing.h" in text
                response.update(summary="Saw the check")
        else:
            assert "do not follow" not in text and "retained error" in text
            response.update(summary="Read diagnostics")
    elif "RewritePreferences" in text:
        assert "Unsaved preference" in text and "Sketch files (data only)" not in text
        response.update(files=[dict(name="AGENTS.md",text="Use Finnish.\n")])
    elif "NoActionEdit" in text:
        assert "Use Finnish." not in text and "AGENTS.md (workflow preferences" not in text
        response.update(files=[dict(name="Demo.ino",text="void setup(){}\nvoid loop(){}\n")])
    elif "PairTest" in text:
        assert "INPUT_PULLUP" in text and "hidden.h" in text and "Editor graph" in text
        response.update(action="sample",contact=7,parts=[dict(id="key",kind="Pushbutton",x=320,y=120,rotation=0,value="")],
            connect=[dict(a="key.A",b="uno.D7"),dict(a="key.B",b="uno.GND")],
            files=[dict(name="Demo.ino",text="void setup(){pinMode(7, INPUT_PULLUP);}\r\nvoid loop(){}\r\n"),
                   dict(name="hidden.h",text="// new µ\n")])
    elif "ProbeTest" in text:
        response.update(action="sample",contact=3)
    elif "BlinkTest" in text:
        response.update(action="check")
    elif "Forbidden" in text:
        assert "Sketch files (data only)" not in text and "Editor graph" not in text
        response.update(action="sample")
    else:
        response.update(action="build")
    answer=json.dumps(response)
print(json.dumps(dict(type="item.completed",item=dict(type="agent_message",text=answer))))
print(json.dumps(dict(type="turn.completed")))
)PY");
        script.close();
        CHECK(script.setPermissions(QFile::ReadOwner | QFile::ExeOwner));
        p.client.setChildProcessModifier({});
        p.client.setProgram(script.fileName());
        w.show();
        auto wait = [&] { CHECK(QTest::qWaitFor([&] { return !p.directory; }, 3000)); };
        auto request = [&](QString text, int code = 2, int wiring = 2, int tools = 2, bool cancel = false,
                           int preferences = -1) {
            p.input->setPlainText(text);
            const bool follow = !p.results.isEmpty();
            QTimer::singleShot(0, [=] {
                auto dialog = qobject_cast<QDialog *>(QApplication::activeModalWidget());
                CHECK(dialog);
                auto preview = dialog->findChild<QPlainTextEdit *>();
                CHECK(preview && preview->isReadOnly());
                for (auto box : dialog->findChildren<QComboBox *>()) {
                    if (box->accessibleName() == instructionsFile) {
                        if (preferences >= 0)
                            box->setCurrentIndex(preferences);
                    } else if (box->isEnabled())
                        box->setCurrentIndex(box->accessibleName() == "Sketch"   ? code
                                             : box->accessibleName() == "Wiring" ? wiring
                                                                                 : tools);
                }
                if (text == "Forbidden")
                    CHECK(!preview->toPlainText().contains("hidden.h") &&
                          !preview->toPlainText().contains("Editor graph"));
                if (text == "PairTest" && code == 2)
                    CHECK(preview->toPlainText().contains("hidden.h"));
                if (follow) {
                    CHECK(preview->toPlainText().contains("Untrusted result data"));
                    for (auto check : dialog->findChildren<QCheckBox *>())
                        if (check->text() == "Mock serial")
                            check->click();
                }
                if (cancel)
                    return dialog->reject();
                for (auto button : dialog->findChildren<QPushButton *>())
                    if (button->text() == (follow ? "Send results" : "Send to Codex")) {
                        CHECK(button->isEnabled());
                        button->click();
                        return;
                    }
                CHECK(false);
            });
            if (follow)
                p.nextStep->click();
            else
                p.send->click();
            CHECK(bool(p.directory) != cancel);
            wait();
            CHECK(p.failure.isEmpty());
        };
        CHECK(p.mode->currentText() == "Project agent");
        if (live) {
            for (bool custom : {true, false}) {
                auto sketch = custom ? fixture("Multi", "multi") : Sketch::blink("Blink");
                if (!custom)
                    sketch.files["timing.h"] = sketch.files["timing.h"].toString().replace("250", "500");
                w.install(sketch);
                request(custom ? "ProbeTest" : "BlinkTest");
                CHECK(p.waiting() && !w.control);
                answer(QMessageBox::Yes);
                p.nextStep->click();
                CHECK(w.control && p.running);
                CHECK(QTest::qWaitFor([&] { return !w.control; }, 155000));
                qInfo().noquote() << w.logs->toPlainText();
                CHECK(!p.running && p.results.size() == 3);
                if (custom) {
                    CHECK(!p.results[0].second.contains("D12") && !p.results[1].second.contains("RGB"));
                    const auto pins = w.sampled.value("pins").toObject();
                    const auto samples = pins.value("D12")["samples"].toArray();
                    CHECK(samples.size() >= 3 && samples[1].toArray()[2].toBool() &&
                          !samples.last().toArray()[2].toBool());
                }
                request({});
                if (!custom) {
                    CHECK(w.last["verdict"] == "fail" && p.hasProposal() && !w.control);
                    QTimer::singleShot(0, [] {
                        auto dialog = qobject_cast<QDialog *>(QApplication::activeModalWidget());
                        CHECK(dialog &&
                              dialog->findChild<QPlainTextEdit *>()->toPlainText().contains("timing.h"));
                        dialog->accept();
                    });
                    p.review->click();
                    CHECK(p.waiting() && !p.hasProposal() && !w.control);
                    CHECK(w.snapshot().files == Sketch::blink("Blink").files &&
                          w.snapshot().circuit.isEmpty());
                    answer(QMessageBox::Yes);
                    p.nextStep->click();
                    CHECK(w.control && QTest::qWaitFor([&] { return !w.control; }, 155000));
                    CHECK(p.attempts == 2 && w.last["verdict"] == "pass");
                    qInfo().noquote() << "Repaired" << w.logs->toPlainText();
                    request({});
                }
                CHECK(!p.waiting() &&
                      p.history->toPlainText().contains(custom ? "Saw D12 and RGB" : "Saw the check"));
            }
            return;
        }
        auto blank = Sketch::blank("Demo");
        blank.files["hidden.h"] = "// old";
        w.install(blank);
        QTimer::singleShot(0, [] {
            auto dialog = qobject_cast<QInputDialog *>(QApplication::activeModalWidget());
            CHECK(dialog && dialog->comboBoxItems() == QStringList{"Observe only"});
            dialog->reject();
        });
        w.samplePins();
        CHECK(!w.control && !w.dirty && w.snapshot().circuit.isEmpty());
        request("PairTest");
        CHECK(w.circuit->reviewing() && w.snapshot().circuit.isEmpty());
        p.decideProposal(false);
        CHECK(!w.dirty && !p.circuit && w.snapshot().circuit.isEmpty() && w.switchView->isHidden());
        request("PairTest");
        p.decideProposal(true);
        CHECK(w.dirty && p.circuit && w.snapshot().circuit["version"] == 2 && w.circuit->issue().isEmpty());
        w.install(blank);
        for (auto action : w.findChildren<QAction *>())
            if (action->text() == "Add wiring to sketch")
                action->trigger();
        CHECK(w.switchView->isChecked());
        w.switchView->click();
        const auto before = w.snapshot();
        request("PairTest", 2, 2, 2, true);
        CHECK(p.requests == 0 && !p.hasProposal());
        request("Forbidden", 0, 0, 0);
        CHECK(!p.waiting() && p.state->text().contains("rejected"));
        for (auto pair : {std::pair(1, 2), std::pair(2, 1), std::pair(2, 2)}) {
            p.reset();
            request("PairTest", pair.first, pair.second, pair == std::pair(2, 2) ? 1 : 2);
            CHECK(!p.hasProposal() && !p.waiting() && p.state->text().contains("rejected"));
        }
        p.reset();
        request("PairTest");
        CHECK(w.circuit->reviewing() && p.fileEdits.size() == 2 && w.switchView->isChecked());
        CHECK(w.circuit->reviewPane->findChild<QPlainTextEdit *>()->toPlainText().contains("+ // new µ"));
        p.decideProposal(false);
        CHECK(!p.waiting() && w.snapshot().files == before.files && w.snapshot().circuit == before.circuit);
        request("PairTest");
        w.editor()->appendPlainText("// changed");
        w.editor()->undo();
        p.decideProposal(true);
        CHECK(!p.waiting() && !p.hasProposal() && w.snapshot().circuit == before.circuit);
        request("PairTest");
        p.decideProposal(true);
        CHECK(!p.hasProposal() && p.waiting() && !w.control &&
              w.snapshot().files["hidden.h"] == "// new µ\n");
        CHECK(w.snapshot().files["Demo.ino"].toString().contains("pinMode(7") &&
              w.circuit->issue().isEmpty());
        w.editor()->undo();
        p.nextStep->click();
        CHECK(!p.waiting() && !w.control && p.state->text().contains("changed"));
        p.reset();
        request("BuildTest");
        qputenv("M1A_HOME", "unused");
        answer(QMessageBox::Cancel);
        p.nextStep->click();
        qunsetenv("M1A_HOME");
        CHECK(!w.control && !p.waiting() && p.attempts == 0);
        int calls = 0;
        p.runTool = [&](const QString &action, int pin) {
            CHECK(action == "build" && !pin);
            ++calls;
            return QString();
        };
        p.cancelTool = [&] { p.completed({}, "Cancelled"); };
        request("BuildTest");
        p.nextStep->click();
        CHECK(p.running);
        p.send->click();
        CHECK(!p.running && !p.waiting());
        request("BuildTest");
        p.nextStep->click();
        p.completed({{"Mock build", "retained error"}, {"Mock serial", "do not follow"}}, "Failed");
        request({}, 2, 2, 2, true);
        CHECK(p.waiting() && !p.running);
        request({});
        CHECK(!p.waiting() && p.history->toPlainText().contains("Read diagnostics"));
        p.reset();
        request("LoopTest");
        for (int i = 0; i < 3; ++i) {
            CHECK(p.waiting());
            p.nextStep->click();
            p.completed({{"Mock build", "retained error"}}, "Failed");
            request({});
        }
        CHECK(!p.waiting() && p.state->text().contains("rejected") && calls == 5);
        auto legacy = Sketch::blank("Demo");
        legacy.files.remove(instructionsFile);
        w.install(legacy);
        CHECK(!p.instructionsAccess && p.instructionsButton->text().contains("Create"));
        const auto firmware = w.snapshot().request(false);
        p.instructionsButton->click();
        CHECK(w.dirty && p.instructionsAccess == 1 &&
              w.tabs->tabText(w.tabs->currentIndex()) == instructionsFile);
        w.editor()->appendPlainText("Unsaved preference");
        const auto original = w.files;
        request("RewritePreferences", 0, 0, 0);
        CHECK(!p.hasProposal() && p.state->text().contains("rejected"));
        request("RewritePreferences", 0, 0, 0, false, 2);
        CHECK(p.hasProposal() && p.instructionsAccess == 1);
        p.decideProposal(false);
        CHECK(w.files == original);
        request("RewritePreferences", 0, 0, 0, false, 2);
        w.editor()->appendPlainText("stale");
        w.editor()->undo();
        p.decideProposal(true);
        CHECK(w.files == original && !p.hasProposal());
        request("RewritePreferences", 0, 0, 2, false, 2);
        p.decideProposal(true);
        CHECK(w.files.value(instructionsFile) == "Use Finnish.\n" && !p.waiting());
        CHECK(w.snapshot().request(false) == firmware);
        auto saved = w.snapshot();
        w.book.save(saved);
        w.install(w.book.open(saved.name));
        CHECK(!p.instructionsAccess);
        for (int tools : {0, 1}) {
            request("NoActionEdit", 2, 0, tools);
            CHECK(p.hasProposal());
            p.decideProposal(true);
            CHECK(p.waiting() == bool(tools) && !p.running && calls == 5);
            CHECK(p.state->text().contains("Build unverified"));
            if (tools) {
                CHECK(p.action == "build");
                p.dismiss->click();
            }
            w.editor()->undo();
        }
        p.reset();
        p.mode->setCurrentIndex(2);
        p.input->setPlainText("ChatOnly");
        p.send->click();
        wait();
        CHECK(p.history->toPlainText().endsWith("Chat only") && !p.hasProposal());
        p.sourceAccess = 0;
        p.wiringAccess = 1;
        p.toolAccess = 0;
        p.savePreferences(w.settings);
        CodexPanel restored;
        restored.restorePreferences(w.settings);
        CHECK(restored.mode->currentIndex() == 2 && !restored.sourceAccess && restored.wiringAccess == 1 &&
              !restored.toolAccess);
    }

    static void circuitChat(const QString &root, const QString &script) {
        // Start with an active canvas, independent of the source dialogs in chat().
        Window window(root);
        auto &panel = *window.agent;
        panel.mode->setCurrentIndex(0);
        panel.client.setChildProcessModifier({});
        panel.client.setProgram(script);
        window.show();
        CHECK(QTest::qWaitForWindowActive(&window, 2000));
        auto c = window.circuit;
        auto kit = fixture("Repair");
        auto wires = kit.circuit["wires"].toArray();
        wires.removeFirst();
        kit.circuit["wires"] = wires;
        window.install(kit);
        CHECK(panel.includeCircuit->isVisible() && panel.includeCircuit->isChecked());
        const auto original = c->graph();
        auto sendCircuit = [&](QString question, bool share = false, bool cancel = false,
                               bool follow = false) {
            if (!follow)
                panel.reset();
            panel.input->setPlainText(question);
            c->freeMode->setChecked(question == "AddChannel freely");
            panel.includeSketch->setChecked(share);
            panel.inspect->setChecked(true);
            CHECK(panel.sharedData->isVisible() && panel.sharedData->isReadOnly());
            const auto data = panel.sharedData->toPlainText().toUtf8();
            CHECK(data.contains("void setup") == share);
            CHECK(data.contains("Proposal base: Circuit wiring") && data.contains("\"nets\"") &&
                  data.contains("unwired") && data.contains("connectivity_sha256"));
            CHECK(!data.contains("other.h") && !data.contains("private data here"));
            if (question == "KitRepair")
                CHECK(data.contains("floating or miswired") && data.contains("kitPins"));
            if (question == "AddChannel")
                CHECK(data.contains("\"library\"") && data.contains("\"Pushbutton\":[\"A\",\"B\"]"));
            panel.inspect->click();
            CHECK(!panel.directory && panel.input->toPlainText() == question);
            if (cancel)
                return;
            QTest::keyClick(panel.input, Qt::Key_Return);
            CHECK(!QApplication::activeModalWidget() && panel.prompt.contains(data) && !panel.autoEdit);
            CHECK(panel.prompt.contains("20-unit grid"));
            CHECK(panel.prompt.contains(question == "AddChannel freely" ? "Free placement requested"
                                                                        : "Grid snapping is enforced"));
            CHECK(QTest::qWaitFor([&] { return !panel.directory; }, 3000));
            CHECK(!panel.includeSketch->isChecked() && !QApplication::activeModalWidget());
        };
        auto click = [&](QString name) {
            CHECK(c->reviewing());
            for (auto button : c->reviewPane->findChildren<QPushButton *>())
                if (button->text() == name) {
                    CHECK(button->isVisible() && button->isEnabled());
                    button->click();
                    return;
                }
            CHECK(false);
        };
        auto decide = [&](QString match, bool accept, bool stale = false) {
            CHECK(panel.hasProposal() && !panel.review->isVisible());
            CHECK(c->reviewing() && !c->library->isEnabled());
            auto diff = c->reviewPane->findChild<QPlainTextEdit *>();
            CHECK(diff && diff->toPlainText().contains(match));
            if (!panel.proposedDesign.isEmpty()) {
                auto preview = c->comparison;
                CHECK(preview && preview->isVisible() && preview->graph == panel.proposedDesign["graph"]);
                CHECK(preview->before == c->board && preview->view == Board::View::Changes);
                CHECK(window.snapshot().circuit == c->board->graph);
                if (panel.target >= 0)
                    CHECK(diff->toPlainText().contains("+ sw.A ↔ uno.D7"));
                const auto fit = preview->transform();
                const auto center = preview->rect().center();
                QTest::mousePress(preview, Qt::LeftButton, {}, center);
                QTest::mouseRelease(preview, Qt::LeftButton, {}, center + QPoint(15, 5));
                const auto position = preview->transform();
                CHECK(fit != position);
                const auto changes = preview->grab().toImage();
                click("Before");
                auto before = preview->grab().toImage();
                click("After");
                const auto after = preview->grab().toImage();
                CHECK(before != after && before != changes && after != changes);
                CHECK(preview->transform() == position);
                click("Fit");
                CHECK(preview->transform() == fit);
                click(panel.target >= 0 ? "Diff + sketch" : "Diff");
                CHECK(diff->isVisible() && !preview->isVisible());
                click("Changes");
                CHECK(!diff->isVisible() && preview->isVisible());
            } else
                CHECK(diff->isVisible());
            if (stale) {
                c->clear->click();
                c->undo->click();
            }
            click(accept ? "Accept" : "Undo");
            CHECK(!panel.hasProposal() && !c->reviewing() && c->library->isEnabled());
        };
        panel.includeCircuit->click();
        panel.input->setPlainText("Hello");
        QTest::keyClick(panel.input, Qt::Key_Return);
        CHECK(panel.directory && !panel.prompt.contains("Proposal base") &&
              !panel.prompt.contains("kitPins"));
        CHECK(QTest::qWaitFor([&] { return !panel.directory; }, 3000));
        panel.includeCircuit->click();
        sendCircuit("KitRepair", false, true);
        sendCircuit("KitRepair");
        CHECK(c->comparison && c->comparison->modified == QSet<QString>({"uno", "sw"}));
        CHECK(c->comparison->addedWires.size() == 1 && c->comparison->removedWires.isEmpty());
        decide("+ sw.A ↔ uno.D2", false);
        CHECK(c->graph() == original && !window.dirty);
        sendCircuit("KitRepair");
        decide("+ sw.A ↔ uno.D2", true, true);
        CHECK(panel.state->text().contains("changed") && c->graph() == original);
        sendCircuit("KitRepair");
        decide("+ sw.A ↔ uno.D2", true);
        CHECK(c->issue().isEmpty() && window.dirty && c->history.size() == 1);
        c->undo->click();
        CHECK(c->graph() == original);
        panel.reset();
        panel.input->setPlainText("KitRepair");
        panel.send->click();
        c->clear->click();
        c->undo->click();
        CHECK(QTest::qWaitFor([&] { return !panel.directory; }, 3000));
        CHECK(!c->reviewing() && panel.state->text().contains("changed") && c->graph() == original);
        sendCircuit("BadPin");
        CHECK(!panel.hasProposal() && panel.state->text().contains("Invalid") && c->graph() == original);

        auto custom = fixture("Components");
        custom.circuit["version"] = 2;
        window.install(custom);
        const auto base = c->graph();
        {
            auto moved = base;
            auto positions = base["layout"].toObject();
            positions["r1"] = QJsonArray{420, 300};
            moved["layout"] = positions;
            moved["rotations"] = QJsonObject{{"led", 90}};
            Board preview(nullptr);
            preview.showProposal(*c->board, QJsonObject{{"graph", moved},
                                                        {"components", c->board->components},
                                                        {"pins", c->board->catalog}});
            CHECK(preview.graph != base && preview.modified.isEmpty());
            CHECK(preview.addedWires.isEmpty() && preview.removedWires.isEmpty());
        }
        sendCircuit("Replace the button with a switch and set r1 to 470 Ω.");
        CHECK(c->comparison && c->comparison->added == QSet<QString>({"toggle"}));
        CHECK(c->comparison->removed == QSet<QString>({"sw"}));
        CHECK(c->comparison->modified == QSet<QString>({"r1", "r2", "uno"}));
        CHECK(c->comparison->addedWires.size() == 3 && c->comparison->removedWires.size() == 3);
        CHECK(!window.dirty && c->history.isEmpty() && window.snapshot().circuit == base);
        CHECK(!window.run->isEnabled() && !window.build->isEnabled());
        CHECK(c->changeList->isVisible() && c->changeList->toPlainText().contains("330 Ω → 470 Ω"));
        CHECK(c->changeList->toPlainText().contains("toggle.A ↔ uno.D2"));
        window.run->click();
        CHECK(!window.control && c->reviewing() && !QApplication::activeModalWidget());
        if (qEnvironmentVariableIsSet("M4_REVIEW_SNAPSHOT"))
            CHECK(window.grab().save(qEnvironmentVariable("M4_REVIEW_SNAPSHOT")));
        decide("470", true);
        CHECK(c->history.size() == 1 && c->graph().value("properties")["r1"]["ohms"] == 470);
        CHECK(!c->graph()["parts"].toObject().contains("sw"));
        CHECK(QTest::qWaitForWindowActive(&window, 2000));
        c->board->setFocus();
        CHECK(c->board->isVisible() && c->board->hasFocus() && c->undo->isEnabled());
        QTest::keyClick(c->board, Qt::Key_Z, Qt::ControlModifier);
        CHECK(c->graph() == base && window.run->isEnabled() && window.build->isEnabled());
        {
            auto moved = base;
            auto positions = base["layout"].toObject();
            positions["r1"] = QJsonArray{420, 300};
            moved["layout"] = positions;
            moved["rotations"] = QJsonObject{{"led", 90}};
            Board preview(nullptr);
            preview.showProposal(*c->board, QJsonObject{{"graph", moved},
                                                        {"components", c->board->components},
                                                        {"pins", c->board->catalog}});
            CHECK(preview.graph != base && preview.modified.isEmpty());
            CHECK(preview.addedWires.isEmpty() && preview.removedWires.isEmpty());
        }
        sendCircuit("Replace the button with a switch and set r1 to 470 Ω.");
        panel.clear->click();
        CHECK(!c->reviewing() && !panel.hasProposal() && c->graph() == base);
        auto blank = Sketch::blank("Design");
        blank.circuit = QJsonDocument::fromJson(R"({"version":2,"parts":{"uno":"Uno Rev3"},
            "layout":{"uno":[60,30]},"wires":[]})")
                            .object();
        blank.files["other.h"] = "// private data here";
        window.book.save(blank);
        window.install(blank);
        const auto source = window.editor();
        source->appendPlainText("// password = blocked");
        panel.includeSketch->setChecked(true);
        panel.input->setPlainText("Check wiring");
        panel.send->click();
        CHECK(!panel.directory && panel.state->text().contains("credential"));
        source->undo();
        sendCircuit("AddChannel");
        CHECK(!panel.hasProposal() && panel.state->text().contains("not shared"));
        sendCircuit("AddChannel freely", true);
        CHECK(panel.proposedDesign["graph"].toObject()["layout"].toObject()["sw"].toArray() ==
              QJsonArray({310, 150}));
        source->appendPlainText("// newer");
        source->undo();
        click("Accept");
        CHECK(panel.state->text().contains("changed") && c->graph() == blank.circuit);
        sendCircuit("AddChannel", true);
        auto allowed = panel.canEditCircuit;
        panel.canEditCircuit = [] { return false; };
        decide("pinMode(7, INPUT_PULLUP)", true);
        panel.canEditCircuit = allowed;
        CHECK(c->graph() == blank.circuit && source->toPlainText() == blank.files["Design.ino"]);
        sendCircuit("AddChannel", true);
        decide("pinMode(7, INPUT_PULLUP)", true);
        CHECK(c->graph()["layout"].toObject()["sw"].toArray() == QJsonArray({307, 144}));
        CHECK(c->issue().isEmpty() && c->agentContext().contains("sw D7 INPUT_PULLUP") &&
              source->toPlainText().contains("digitalRead(7)") && window.dirty && !window.control);
        CHECK(window.save());
        const auto disk = window.book.open("Design");
        CHECK(disk.circuit == c->graph() && disk.files == window.snapshot().files);
        source->undo();
        c->undo->click();
        CHECK(window.snapshot().files == blank.files && c->graph() == blank.circuit);
        sendCircuit("Advice");
        CHECK(panel.history->toPlainText().endsWith("What should happen on a press?") &&
              !panel.hasProposal());
        sendCircuit("SketchOnly", true, false, true);
        decide("+ void setup(){}", true);
        CHECK(source->toPlainText() == "void setup(){}\nvoid loop(){}\n" && c->graph() == blank.circuit);
    }
#endif

    static void answer(QMessageBox::StandardButton id) {
        QTimer::singleShot(0, [id] {
            auto prompt = qobject_cast<QMessageBox *>(QApplication::activeModalWidget());
            CHECK(prompt && prompt->button(id));
            prompt->button(id)->click();
        });
    }
    static void dialog(const QString &value) {
        QTimer::singleShot(0, [value] {
            if (auto chooser = qobject_cast<QFileDialog *>(QApplication::activeModalWidget())) {
                if (value.isNull()) {
                    chooser->reject();
                    return;
                }
                auto path = value;
                if (QDir::isRelativePath(path)) {
                    if (chooser->acceptMode() == QFileDialog::AcceptOpen)
                        path += "/" + value + ".ino";
                    path = chooser->directory().filePath(path);
                }
                chooser->setDirectory(QFileInfo(path).path());
                chooser->selectFile(path);
                static_cast<QDialog *>(chooser)->accept();
                return;
            }
            auto prompt = qobject_cast<QInputDialog *>(QApplication::activeModalWidget());
            CHECK(prompt);
            if (value.isNull()) {
                prompt->reject();
                return;
            }
            prompt->setTextValue(value);
            prompt->accept();
        });
    }
    static void locations(const QString &root, const QString &outside) {
        Window w(root);
        CHECK(QDir().mkdir(outside));
        QFile other(outside + "/unrelated.txt");
        CHECK(other.open(QIODevice::WriteOnly));
        other.close();
        auto sketch = Sketch::blink("Pulse");
        w.book.save(sketch);
        w.install(sketch);
        w.editor()->appendPlainText("// external only");
        dialog({});
        w.change(false);
        CHECK(w.dirty && w.document.parent.isEmpty());
        dialog(outside + "/Pulse.ino");
        CHECK(w.save(true) && w.document.parent == outside);
        const auto main = outside + "/Pulse/Pulse.ino";
        CHECK(w.project->toolTip().contains(outside + "/Pulse"));
        CHECK(w.book.openFile(main).files == w.snapshot().files);
        CHECK(w.book.open("Pulse").files == sketch.files);
        w.editor()->appendPlainText("// second edit");
        w.book.recover(w.snapshot());
        CHECK(w.book.draft()->revision.isEmpty() && w.book.draft()->parent.isEmpty());
        CHECK(w.save() && w.book.openFile(main).files == w.snapshot().files);
        w.change(true);
        dialog(main);
        w.change(false);
        CHECK(w.document.parent == outside && w.document.files.contains("timing.h"));
        w.book.saveSource(w.document, "timing.h", "// external");
        CHECK(w.book.openFile(main).files["timing.h"] == "// external");
        CHECK(w.book.open("Pulse").files == sketch.files);
        denied([&] { w.book.openFile(outside + "/Pulse/Other.ino"); });
        denied([&] { w.book.chooseDestination(sketch, outside + "/../Escape"); });
        denied([&] { w.book.chooseDestination(sketch, outside + "/Pulse/Nested"); });
        w.book.chooseDestination(sketch, outside + "/Pulse");
        denied([&] { w.book.save(sketch); });
#ifdef Q_OS_UNIX
        CHECK(QFile::link(outside, root + "/Alias"));
        denied([&] { w.book.openFile(root + "/Alias/Pulse/Pulse.ino"); });
        denied([&] { w.book.chooseDestination(sketch, root + "/Alias/Test"); });
#endif
    }
    static void fileActions(const QString &root) {
        Window w(root);
        auto sketch = Sketch::blank("Project");
        sketch.files.insert("a.h", "// a");
        sketch.files.insert("b.h", "// b");
        sketch.files.insert("c.cpp", "// c");
        w.book.save(sketch);
        w.install(sketch);
        w.show();
        CHECK(QTest::qWaitForWindowActive(&w, 2000));
        auto tree = w.tree;
        auto point = [&](int index) {
            return tree->visualItemRect(tree->topLevelItem(0)->child(index)).center();
        };
        auto click = [&](int index, Qt::KeyboardModifiers modifiers) {
            QTest::mouseClick(tree->viewport(), Qt::LeftButton, modifiers, point(index));
        };
        click(1, Qt::NoModifier);
        click(3, Qt::ControlModifier);
        CHECK(w.selectedFiles() == QStringList({"a.h", "c.cpp"}) && w.tabs->count() == 2);
        QTest::mouseClick(tree->viewport(), Qt::RightButton, Qt::NoModifier, point(1));
        CHECK(w.selectedFiles() == QStringList({"a.h", "c.cpp"}));
        QTimer::singleShot(0, [] {
            auto menu = qobject_cast<QMenu *>(QApplication::activePopupWidget());
            CHECK(menu);
            bool explained = false;
            for (auto action : menu->actions()) {
                if (action->text().startsWith("Rename")) {
                    CHECK(!action->isEnabled());
                    const auto point = menu->actionGeometry(action).center();
                    QHelpEvent hover(QEvent::ToolTip, point, menu->mapToGlobal(point));
                    QApplication::sendEvent(menu, &hover);
                    CHECK(QToolTip::text() == "Select one file to rename it.");
                    explained = true;
                }
            }
            CHECK(explained);
            for (auto action : menu->actions())
                if (action->text() == "Copy names") {
                    CHECK(action->isEnabled());
                    action->trigger();
                    menu->close();
                    return;
                }
            CHECK(false);
        });
        w.fileMenu(point(1));
        CHECK(QApplication::clipboard()->text() == "a.h\nc.cpp");
        click(1, Qt::NoModifier);
        click(3, Qt::ShiftModifier);
        CHECK(w.selectedFiles() == QStringList({"a.h", "b.h", "c.cpp"}));
        QTest::keyClick(tree, Qt::Key_Return);
        CHECK(w.tabs->count() == 4);
        w.closeFiles({"a.h", "c.cpp"});
        CHECK(w.tabs->count() == 2);
        w.duplicateFiles({"a.h", "b.h"});
        CHECK(w.files["a_copy.h"] == "// a" && w.files["b_copy.h"] == "// b");
        const auto before = w.files;
        w.duplicateFiles({"a.h", "b.h", "c.cpp"});
        CHECK(w.files == before);
        dialog("a.h");
        w.renameFile("b.h");
        CHECK(w.files == before);
        dialog("renamed.h");
        w.renameFile("b.h");
        CHECK(w.files["renamed.h"] == "// b" && !w.files.contains("b.h"));
        w.deleteFiles({"Project.ino", "a.h"});
        CHECK(w.files.contains("Project.ino") && w.files.contains("a.h"));
        answer(QMessageBox::Cancel);
        w.deleteFiles({"a.h", "c.cpp"});
        CHECK(w.files.contains("c.cpp"));
        answer(QMessageBox::Yes);
        w.deleteFiles({"a.h", "c.cpp"});
        CHECK(!w.files.contains("a.h") && !w.files.contains("c.cpp"));
        auto pending = w.snapshot();
        denied([&] { w.book.save(pending); });
        answer(QMessageBox::Cancel);
        CHECK(!w.save() && w.book.open("Project").files == sketch.files);
        answer(QMessageBox::Save);
        CHECK(w.save() && w.book.open("Project").files == w.files);
    }
    static void editor(const QString &root) {
        {
            Window w(root);
            auto menus = w.findChild<QMenuBar *>();
            CHECK(menus && !w.findChild<QLabel *>("chip") && !w.findChild<QLabel *>("brand"));
            QStringList titles;
            for (auto action : menus->actions()) {
                titles << action->text().remove('&');
                CHECK(action->menu() && !action->menu()->isEmpty());
            }
            CHECK(titles == QStringList({"File", "Edit", "View", "Project", "Tools", "Help"}));
            CHECK(w.project->text() == "Untitled.ino");
            w.offerRecovery();
            w.show();
            CHECK(QTest::qWaitForWindowExposed(&w, 2000));
            CHECK(QTest::qWaitForWindowActive(&w, 2000));
            // Let the compositor finish the initial configure before testing resize.
            QTest::qWait(100);
            CHECK(!w.dirty && !w.book.draft());
            if (qEnvironmentVariableIsSet("M3_SNAPSHOT"))
                CHECK(w.grab().save(qEnvironmentVariable("M3_SNAPSHOT")));
            CHECK(w.agent->isVisible() && w.agentToggle->isChecked());
            CHECK(w.agent->x() > w.workspace->mapTo(&w, QPoint()).x());
            if (qEnvironmentVariableIsSet("M2B_SNAPSHOT"))
                CHECK(w.grab().save(qEnvironmentVariable("M2B_SNAPSHOT")));
            const int before = w.tabs->width();
            QTest::mouseClick(w.agentToggle, Qt::LeftButton);
            QTest::qWait(20);
            CHECK(!w.agent->isVisible() && !w.agentToggle->isChecked());
            CHECK(w.tabs->width() > before && w.sidebar->isVisible() && w.output->isVisible());
            w.agent->input->setPlainText("A draft");
            w.agentToggle->click();
            QTest::qWait(20);
            CHECK(w.tabs->width() == before && w.agent->isVisible());
            CHECK(w.headline->text() == "Ready to measure" && w.detail->text().isEmpty());
            CHECK(w.project->x() > menus->x() && w.board->x() > w.project->x());
            CHECK(w.build->x() > w.board->x() && w.run->x() > w.build->x());
            auto sideAction = menus->actions()[2]->menu()->actions().first();
            sideAction->trigger();
            CHECK(!sideAction->isChecked());
            w.consoleToggle->click();
            w.agentToggle->click();
            CHECK(!w.agent->isVisible() && w.agent->input->toPlainText() == "A draft");
            CHECK(!w.sidebar->isVisible() && w.sidebarToggle->isVisible() && !w.output->isVisible());
            QTest::mouseClick(w.sidebarToggle, Qt::LeftButton);
            QTest::qWait(20);
            CHECK(w.tree->isVisible());
            w.sidebar->setCurrentIndex(1);
            CHECK(w.wave->isVisible());
            CHECK(!w.focus->isVisible() && w.selection->count() == 0);
            w.resize(1024, 640);
            QTest::qWait(30);
            CHECK(w.width() <= 1024 && w.height() <= 640);
            CHECK(w.find->isVisible() && w.find->geometry().right() < w.find->parentWidget()->width());
            w.monitor->capture(QByteArray("PASS 2 Hz\r\n"));
            w.monitor->start(false);
            QTest::qWait(100);
            CHECK(w.monitor->received == 11 && !w.monitor->active());
            w.monitor->beginLive();
            w.monitor->start(true);
            CHECK(!w.monitor->active() && w.monitor->received == 0);
            w.monitor->updateLive(5000, QByteArray(4096, 'x'));
            w.monitor->capture("stale replay");
            CHECK(w.monitor->received == 5000 && w.monitor->retained() == 4096);
            auto counts = w.monitor->findChild<QLabel *>();
            CHECK(counts->text().contains("904 B evicted"));
            w.monitor->endLive(false);
            CHECK(counts->text().contains("Incomplete"));
            w.monitor->beginLive();
            CHECK(w.monitor->received == 0);
            w.monitor->endLive(true);
            w.port->setCurrentIndex(1);
            CHECK(w.monitor->received == 0);
            w.monitor->start(true);
            QTest::qWait(180);
            w.monitor->stop();
            CHECK(w.monitor->received >= 100000 && w.monitor->retained() == 65536);
#ifdef Q_OS_LINUX
            const auto unoInput = w.snapshot().request(false);
            QSet<QString> targets;
            CHECK(w.board->count() == 20);
            for (int i = 1; i < w.board->count() - 1; ++i) {
                w.board->setCurrentIndex(i);
                CHECK(w.targetId() == w.board->currentData().toString());
                CHECK(w.processor->isVisible() == (w.processor->count() > 0));
                for (int j = 0; j < std::max(1, w.processor->count()); ++j) {
                    if (w.processor->count())
                        w.processor->setCurrentIndex(j);
                    const auto input = w.snapshot().request(false);
                    const auto id = QJsonDocument::fromJson(input)["board"].toString();
                    CHECK(input != unoInput && !id.isEmpty() && !targets.contains(id));
                    CHECK(w.agent->context->text().contains(w.targetName()));
                    targets.insert(id);
                }
                CHECK(w.build->isEnabled() && !w.run->isEnabled() && !w.agent->canEditCircuit());
                w.start(true);
                CHECK(!w.control && w.status->text().contains("require Arduino Uno"));
            }
            CHECK(targets.size() == 27 && targets.contains("esp32s3") && targets.contains("esp32cam") &&
                  targets.contains("mega1280") && targets.contains("pro168-8"));
#endif
            w.board->setCurrentText("No board");
            w.run->click();
            CHECK(!w.control);
            w.board->setCurrentIndex(0);
            qunsetenv("M1A_HOME");
#ifdef Q_OS_LINUX
            answer(QMessageBox::Cancel);
#endif
            QTest::keyClick(w.editor(), Qt::Key_F5);
#ifdef Q_OS_LINUX
            CHECK(!w.control && w.logs->toPlainText().contains("Set up Uno tools"));
            // An occupied destination must fail before any network or tool access.
            qputenv("M1A_HOME", QFile::encodeName(root));
            QTimer::singleShot(0, [] {
                auto prompt = qobject_cast<QMessageBox *>(QApplication::activeModalWidget());
                CHECK(prompt && prompt->defaultButton() == prompt->button(QMessageBox::Cancel));
                for (auto button : prompt->buttons())
                    if (prompt->buttonRole(button) == QMessageBox::AcceptRole) {
                        button->click();
                        return;
                    }
                CHECK(false);
            });
            w.setupUno();
            CHECK(!w.control && w.logs->toPlainText().contains("already exists"));
#else
            CHECK(!w.control && w.logs->toPlainText().contains("M1A_HOME"));
#endif
            CHECK(w.logs->isVisible() && w.consoleToggle->isChecked());
            w.output->setCurrentWidget(w.monitor);
            CHECK(w.port->isVisible());
            w.output->setCurrentIndex(0);
            qputenv("M1A_HOME", QFile::encodeName(root + "/unavailable"));
#ifdef Q_OS_LINUX
            w.board->setCurrentText("Arduino Nano");
            QTimer::singleShot(0, [&w] {
                auto prompt = qobject_cast<QMessageBox *>(QApplication::activeModalWidget());
                CHECK(prompt && prompt->text().contains("for Arduino Nano · ATmega328P?"));
                w.processor->setCurrentText("ATmega168");
                prompt->button(QMessageBox::Yes)->click();
            });
            w.build->click();
            CHECK(!w.control && w.status->text().contains("Snapshot changed"));
            w.board->setCurrentIndex(0);
#endif
            answer(QMessageBox::Cancel);
            w.run->click();
            CHECK(!w.control && !QFile::exists(root + "/unavailable"));
            answer(QMessageBox::Yes);
            w.run->click();
            for (int i = 0; i < 100 && w.control; ++i)
                QTest::qWait(10);
            CHECK(!w.control && w.run->isEnabled() && !QFile::exists(root + "/unavailable"));
            CHECK(w.tabs->count() == 1 &&
                  !w.editor()->document()->firstBlock().layout()->formats().isEmpty());
            auto source = w.editor();
            w.activateWindow();
            source->setFocus();
            CHECK(QTest::qWaitForWindowActive(&w, 2000));
            QTest::keyClick(source, Qt::Key_F, Qt::ControlModifier);
            CHECK(w.find->hasFocus());
            QTest::keyClicks(w.find, "setup");
            QTest::keyClick(w.find, Qt::Key_Return);
            CHECK(source->textCursor().selectedText() == "setup");
            QTest::keyClick(source, Qt::Key_C, Qt::ControlModifier);
            CHECK(QApplication::clipboard()->text() == "setup");
            source->moveCursor(QTextCursor::End);
            QTest::keyClick(source, Qt::Key_V, Qt::ControlModifier);
            CHECK(source->toPlainText().endsWith("setup"));
            QTest::keyClick(source, Qt::Key_Z, Qt::ControlModifier);
            CHECK(!source->toPlainText().endsWith("setup"));
            w.add("extra.h", "// header\n");
            w.tabs->setCurrentIndex(0);
            QTest::keyClick(source, Qt::Key_Tab, Qt::ControlModifier);
            CHECK(w.tabs->currentIndex() == 1);
            auto previous = w.editor()->toPlainText();
            w.editor()->insertPlainText(QString(65537, 'x'));
            CHECK(w.editor()->toPlainText() == previous);
            dialog("Sketch");
            CHECK(w.save());
            w.editor()->moveCursor(QTextCursor::End);
            QInputMethodEvent ime;
            ime.setCommitString("// 測定 µ");
            QApplication::sendEvent(w.editor(), &ime);
            CHECK(w.editor()->toPlainText().endsWith("測定 µ"));
            QTest::qWait(500);
            CHECK(w.book.draft()->files == w.snapshot().files);
            answer(QMessageBox::Cancel);
            CHECK(!w.close());
            // Destruction without a close event simulates losing the session.
        }
        Window next(root);
        answer(QMessageBox::Yes);
        next.offerRecovery();
        CHECK(next.dirty && next.snapshot().files["extra.h"].toString().endsWith("測定 µ"));
        CHECK(next.save() && !next.book.draft());
        CHECK(next.book.open("Sketch").files == next.snapshot().files);
        next.show();
        next.change(true);
        CHECK(next.document.name == "Untitled" && !next.dirty && next.document.revision.isEmpty());
        dialog("extra.cpp");
        for (auto button : next.findChildren<QPushButton *>())
            if (button->text() == "+ File")
                button->click();
        CHECK(next.tabs->count() == 2 && next.tabs->currentIndex() == 1);
        next.editor()->insertPlainText("int value = 123;\n");
        CHECK(next.project->text() == "Untitled.ino *");
        const auto untitled = next.snapshot().files;
        dialog({});
        CHECK(!next.save() && next.snapshot().files == untitled && next.dirty);
        dialog("Second");
        CHECK(next.save());
        CHECK(next.tabs->tabText(0) == "Second.ino" && !next.dirty);
        CHECK(next.project->text() == "Second.ino");
        auto expected = next.snapshot().files;
        CHECK(expected["Second.ino"] == untitled["Untitled.ino"] &&
              expected["extra.cpp"] == untitled["extra.cpp"]);
        dialog("Sketch");
        next.change(false);
        CHECK(next.document.name == "Sketch" && next.tabs->count() == 1 &&
              next.tree->topLevelItem(0)->childCount() == 3);
        const auto request = next.snapshot().request(false);
        auto headerItem = next.tree->topLevelItem(0)->child(1);
        CHECK(headerItem->text(0) == "extra.h");
        QTest::mouseClick(next.tree->viewport(), Qt::LeftButton, Qt::NoModifier,
                          next.tree->visualItemRect(headerItem).center());
        CHECK(next.tabs->count() == 2 && next.tabs->currentIndex() == 1);
        next.openFile("extra.h");
        CHECK(next.tabs->count() == 2 && next.snapshot().request(false) == request);
        next.editor()->appendPlainText("// unsaved header");
        CHECK(headerItem->text(0).contains("●"));
        next.editor()->selectAll();
        const auto selected = next.editor()->textCursor().selectedText();
        const auto modified = next.snapshot().request(false);
        next.activateWindow();
        CHECK(QTest::qWaitForWindowActive(&next, 2000));
        QTest::keyClick(next.editor(), Qt::Key_W, Qt::ControlModifier);
        CHECK(next.tabs->count() == 1);
        CHECK(next.snapshot().request(false) == modified);
        next.tree->setCurrentItem(headerItem);
        QTest::keyClick(next.tree, Qt::Key_Return);
        CHECK(next.tabs->count() == 2 && next.editor()->textCursor().selectedText() == selected);
        auto bar = next.tabs->tabBar();
        auto drag = [](QTabBar *bar, QPoint from, QPoint to) {
            QTest::mousePress(bar, Qt::LeftButton, Qt::NoModifier, from);
            QTest::mouseMove(bar, to);
            QTest::mouseRelease(bar, Qt::LeftButton, Qt::NoModifier, to);
        };
        drag(bar, bar->tabRect(1).center(), bar->tabRect(0).center() - QPoint(8, 0));
        CHECK(next.tabs->tabText(0) == "extra.h" && next.tabs->currentIndex() == 0);
        QTest::mouseClick(bar->tabButton(1, QTabBar::RightSide), Qt::LeftButton);
        CHECK(next.tabs->count() == 1 && next.tabs->tabText(0) == "extra.h");
        const auto only = bar->tabRect(0);
        drag(bar, only.center(), only.topRight() + QPoint(70, 10));
        CHECK(bar->tabRect(0) == only && next.editor()->textCursor().selectedText() == selected);
        QTest::mouseClick(bar->tabButton(0, QTabBar::RightSide), Qt::LeftButton);
        CHECK(!next.editor() && next.emptyEditor->isVisible() && next.snapshot().request(false) == modified);
        QTest::qWait(450);
        CHECK(next.book.draft()->files == next.snapshot().files);
        dialog("Copy");
        CHECK(next.save(true) && next.book.open("Copy").files == next.snapshot().files);
        CHECK(next.snapshot().files.contains("Copy.ino") && !next.snapshot().files.contains("Sketch.ino"));
        next.built = next.snapshot().request(false);
        next.logs->setPlainText("<sketch>/extra.h:2:1: error: test");
        next.diagnostic();
        CHECK(next.tabs->count() == 1 && next.tabs->tabText(0) == "extra.h" &&
              next.editor()->textCursor().blockNumber() == 1);
        dialog("Second");
        next.change(false);
        CHECK(next.document.name == "Second" && next.snapshot().files == expected);
        next.editor()->insertPlainText("// unsaved");
        answer(QMessageBox::Discard);
        CHECK(next.close() && !next.book.draft());
    }
    static void layout(const QString &root) {
        auto same = [](const QList<int> &a, const QList<int> &b) {
            if (a.size() != b.size())
                return false;
            for (int i = 0; i < a.size(); ++i) {
                const int delta = a[i] - b[i];
                if (delta < -2 || delta > 2)
                    return false;
            }
            return true;
        };
        const QSize size(780, 600);
        QList<int> mainSizes, contentSizes;
        {
            Window w(root);
            w.show();
            CHECK(QTest::qWaitForWindowExposed(&w, 2000));
            QTest::qWait(100);
            CHECK(w.agent->isVisible() && w.sidebar->isVisible() && w.output->isVisible());
            w.mainSplit->setSizes({280, 480, 340});
            w.contentSplit->setSizes({540, 120});
            w.consoleToggle->click();
            QTest::qWait(20);
            auto &chat = *w.agent;
            chat.model->setCurrentIndex(3);
            chat.effort->setCurrentIndex(2);
            for (int i = 0; i < 20; ++i) {
                chat.input->setPlainText(QString("Note %1").arg(i));
                chat.switchSession();
            }
            chat.messages = {{CodexPanel::Author::User, "Hello µ"},
                             {CodexPanel::Author::Codex, "Done", "gpt-6.1-terra", "xhigh"}};
            chat.requests = 1;
            chat.tokens = 456;
            mainSizes = w.mainSplit->sizes();
            contentSizes = w.contentSplit->sizes();
            CHECK(!w.output->isVisible() && !w.consoleToggle->isChecked());
            CHECK(w.close());
        }
        // The offscreen platform clamps restored windows to its fixed screen.
        // Drop the geometry key so the next window checks divider restoration at
        // the full construction width instead.
        {
            QSettings settings(root + "/.layout", QSettings::IniFormat);
            settings.remove("window/geometry");
        }
        {
            Window w(root);
            w.show();
            CHECK(QTest::qWaitForWindowExposed(&w, 2000));
            CHECK(QTest::qWaitForWindowActive(&w, 2000));
            QTest::qWait(100);
            CHECK(w.agent->isVisible() && w.agentToggle->isChecked());
            CHECK(w.sidebar->isVisible() && w.sidebarToggle->isChecked());
            CHECK(!w.output->isVisible() && !w.consoleToggle->isChecked());
            auto &chat = *w.agent;
            CHECK(chat.model->currentIndex() == 3 && chat.effort->currentIndex() == 2);
            CHECK(chat.recent->count() == 20 && chat.sessions.last().draft == "Note 1");
            CHECK(chat.recent->item(0)->text().contains("✓"));
            CHECK(!chat.recent->item(1)->text().contains("✓"));
            denied([&] { chat.restoreChats("invalid\n"); });
            chat.switchSession(0);
            CHECK(chat.history->toPlainText().contains("Hello µ") && chat.tokens == 456);
            CHECK(chat.history->toPlainText().endsWith("Done") && chat.requests == 1);
            CHECK(chat.history->toPlainText().contains("gpt-6.1-terra · xhigh"));
            CHECK(same(w.mainSplit->sizes(), mainSizes));
            CHECK(same(w.contentSplit->sizes(), contentSizes));
            // Let the compositor acknowledge new minimum sizes after changing the
            // chat or visible panes. A late configure can undo the next resize.
            QTest::qWait(100);
            w.resize(1024, 640);
            QTest::qWait(30);
            CHECK(w.width() <= 1024 && w.height() <= 640);
            w.sidebarToggle->click();
            w.agentToggle->click();
            QTest::qWait(100);
            w.resize(size);
            QTest::qWait(30);
            CHECK(w.size() == size);
            CHECK(w.run->geometry().right() < w.run->parentWidget()->width());
            CHECK(w.project->width() >= w.project->fontMetrics().horizontalAdvance("Untitled.ino *"));
            CHECK(w.close());
        }
        {
            Window w(root);
            w.show();
            CHECK(QTest::qWaitForWindowExposed(&w, 2000));
            QTest::qWait(100);
            const auto screen = QGuiApplication::primaryScreen()->availableGeometry();
            if (screen.width() >= size.width() && screen.height() >= size.height())
                CHECK(w.size() == size);
            CHECK(!w.sidebar->isVisible() && !w.sidebarToggle->isChecked());
            CHECK(!w.agent->isVisible() && !w.agentToggle->isChecked());
            CHECK(!w.output->isVisible() && !w.consoleToggle->isChecked());
            w.sidebarToggle->click();
            w.agentToggle->click();
            w.consoleToggle->click();
            QTest::qWait(20);
            CHECK(w.close());
        }
        {
            Window w(root);
            w.show();
            CHECK(QTest::qWaitForWindowExposed(&w, 2000));
            QTest::qWait(100);
            CHECK(w.sidebar->isVisible() && w.sidebarToggle->isChecked());
            CHECK(w.agent->isVisible() && w.agentToggle->isChecked());
            CHECK(w.output->isVisible() && w.consoleToggle->isChecked());
            CHECK(w.close());
        }
    }
    static void unnamedDraft(const QString &root) {
        {
            Window w(root);
            w.change(true, true);
            CHECK(w.book.list().isEmpty() && !w.dirty);
            w.editor()->insertPlainText("// before first save\n");
            QTest::qWait(450);
            CHECK(w.book.draft() && w.book.draft()->revision.isEmpty());
        }
        Window restored(root);
        answer(QMessageBox::Yes);
        restored.offerRecovery();
        CHECK(restored.dirty && !restored.snapshot().circuit.isEmpty());
        dialog("Recovered");
        CHECK(restored.save() && !restored.book.draft());
        auto saved = restored.book.open("Recovered");
        CHECK(saved.files["Recovered.ino"].toString().startsWith("// before first save"));
        CHECK(saved.circuit == restored.snapshot().circuit);
        CHECK(restored.save());
    }
    static void run(Window &w, bool simulate, bool cancel = false) {
        answer(QMessageBox::Yes);
        QElapsedTimer clock;
        clock.start();
        w.start(simulate);
        CHECK(w.control);
        if (cancel) {
            QTest::qWait(100);
            clock.restart();
            w.cancel->click();
        }
        while (w.control && clock.elapsed() < 155000)
            QTest::qWait(10);
        qInfo().noquote() << clock.elapsed() << "ms" << w.status->text() << w.logs->toPlainText()
                          << w.headline->text() << w.detail->text();
        CHECK(!w.control);
        if (cancel)
            CHECK(clock.elapsed() < 5000 && w.status->text() == "Cancelled");
    }
    static void multi(const QString &root, bool live) {
        const auto forward = contacts(root, live, false);
        const auto reversed = contacts(root, live, true);
        CHECK(forward == reversed);
    }
    static QList<quint16> contacts(const QString &root, bool live, bool reverse) {
        Window w(root);
        auto sketch = fixture("Multi", "multi");
        if (reverse) {
            QJsonArray wires;
            for (const auto &wire : sketch.circuit["wires"].toArray()) {
                auto pair = wire.toArray();
                wires.prepend(QJsonArray{pair[1], pair[0]});
            }
            sketch.circuit["wires"] = wires;
        }
        QList<quint16> samples;
        w.install(sketch);
        w.show();
        QTest::qWait(50);
        auto c = w.circuit;
        auto board = c->board;
        CHECK(c->issue().isEmpty());
        if (live) {
            answer(QMessageBox::Yes);
            w.start(true);
            CHECK(w.control);
            QElapsedTimer timer;
            timer.start();
            while (w.control && !c->active() && timer.elapsed() < 125000)
                QTest::qWait(15);
            if (!c->active())
                qWarning() << w.logs->toPlainText();
            CHECK(c->active());
        } else
            c->beginPanel();
        auto click = [&](QString id, Qt::KeyboardModifiers modifiers = {}) {
            auto at = board->transform().map(board->body(id).center()).toPoint();
            QTest::mouseClick(board, Qt::LeftButton, modifiers, at);
        };
        QString serial;
        auto verify = [&](quint16 closed, quint16 lit) {
            CHECK(c->command() == closed);
            constexpr unsigned inputs = (1u << 2) | (1u << 3) | (1u << 8);
            constexpr unsigned outputs = (1u << 13) | (1u << 12) | (1u << 5);
            if (!live)
                c->sample(1 | (inputs & ~closed) | lit | (outputs << 16));
            for (int i = 0; live && i < 100 && (board->lit & outputs) != lit; i++)
                QTest::qWait(10);
            CHECK(c->active());
            samples.append(board->lit & outputs);
            CHECK(board->illuminated("red") == bool(lit & (1 << 13)));
            CHECK(board->illuminated("green") == bool(lit & (1 << 12)));
            CHECK(board->illuminated("blue") == bool(lit & (1 << 5)));
            if (live) {
                serial += QString("RGB %1%2%3\n")
                              .arg(int(bool(lit & 8192)))
                              .arg(int(bool(lit & 4096)))
                              .arg(int(bool(lit & 32)));
                auto view = w.monitor->findChild<QPlainTextEdit *>();
                for (int i = 0; i < 100 && view->toPlainText() != serial; ++i)
                    QTest::qWait(10);
                if (view->toPlainText() != serial)
                    qWarning() << "Expected" << serial << "received" << view->toPlainText()
                               << w.logs->toPlainText();
                CHECK(view->toPlainText() == serial);
                CHECK(w.monitor->received == serial.size() + serial.count('\n'));
                CHECK(!w.port->isEnabled() && w.monitor->isVisible());
            }
        };
        verify(0, 0);
        int current = 0;
        auto change = [&](int next) {
            c->pause->click();
            for (int i = 0; i < 3; ++i) {
                int bit = reverse ? 2 - i : i;
                if ((current ^ next) & (1 << bit))
                    click(QString("abc").mid(bit, 1), bit == 1 ? Qt::NoModifier : Qt::ShiftModifier);
            }
            quint16 closed = ((next & 3) << 2) | ((next & 4) << 6);
            quint16 lit = ((next & 1) << 13) | ((next & 2) << 11) | ((next & 4) << 3);
            CHECK(c->command() == (2 | closed));
            c->pause->click();
            verify(closed, lit);
            current = next;
        };
        // Visit each unordered pair in both directions, starting each group at zero.
        for (int high = 1; high < 8; ++high) {
            change(high);
            for (int low = 1; low < high; ++low) {
                change(low);
                change(high);
            }
            change(0);
        }
        CHECK(samples.size() == 57);
        if (live) {
            w.cancel->click();
            for (int i = 0; i < 200 && w.control; i++)
                QTest::qWait(10);
            CHECK(!w.control && w.status->text() == "Simulation stopped");
            CHECK(w.port->isEnabled() && w.monitor->findChild<QPlainTextEdit *>()->toPlainText() == serial);
        } else
            c->endPanel();
        CHECK(!c->active() && !w.dirty &&
              w.snapshot().circuit == wiring(QJsonDocument(sketch.circuit).toJson())["graph"].toObject());
        return samples;
    }
    static void interactive(const QString &root, bool live) {
        Window w(root);
        auto sketch = fixture("Panel");
        sketch.circuit["version"] = 2;
        w.install(sketch);
        w.show();
        QTest::qWait(50);
        auto c = w.circuit;
        auto b = c->board;
        CHECK(c->issue().isEmpty());
        auto wait = [&](auto ready) {
            QElapsedTimer timer;
            timer.start();
            while (!ready() && w.control && timer.elapsed() < 125000)
                QTest::qWait(15);
            if (!ready())
                qWarning() << w.logs->toPlainText() << c->message->text();
            CHECK(ready());
        };
        if (live) {
            answer(QMessageBox::Yes);
            w.start(true);
            wait([&] { return c->active(); });
        } else {
            c->instances->setCurrentIndex(c->instances->findData("sw"));
            CHECK(c->rotate->isEnabled());
            c->beginPanel();
            CHECK(!c->rotate->isEnabled());
            c->sample(1u | (1u << 2) | (1u << 29));
        }
        CHECK(!b->illuminated("led"));
        auto pos = b->transform().map(b->body("sw").center()).toPoint();
        c->pause->click();
        CHECK(c->command() == 2);
        QTest::qWait(100);
        QTest::mousePress(b, Qt::LeftButton, {}, pos);
        CHECK(c->command() == 6);
        QTest::qWait(100);
        CHECK(!b->illuminated("led"));
        c->pause->click();
        if (!live)
            c->sample(1u | (1u << 13) | (1u << 29));
        wait([&] { return b->illuminated("led"); });
        CHECK(c->message->text().contains("D2 LOW") && c->message->text().contains("D13 HIGH"));
        QTest::mouseRelease(b, Qt::LeftButton, {}, pos);
        CHECK(c->command() == 0);
        if (!live)
            c->sample(1u | (1u << 2) | (1u << 29));
        wait([&] { return !b->illuminated("led"); });
        if (live) {
            QTimer approval;
            QObject::connect(&approval, &QTimer::timeout, &w, [&] {
                if (auto prompt = qobject_cast<QMessageBox *>(QApplication::activeModalWidget())) {
                    approval.stop();
                    prompt->button(QMessageBox::Yes)->click();
                }
            });
            approval.start(10);
            c->restart->click();
            wait([&] { return !approval.isActive() && c->active(); });
            CHECK(!b->illuminated("led"));
            w.cancel->click();
            wait([&] { return !w.control; });
            CHECK(w.status->text() == "Simulation stopped");
            auto wires = sketch.circuit["wires"].toArray();
            wires[0] = QJsonArray{"uno.D13", "sw.A"};
            wires[4] = QJsonArray{"uno.D2", "r1.1"};
            sketch.circuit["wires"] = wires;
            w.install(sketch);
            run(w, true);
            CHECK(w.logs->toPlainText().contains("Driver conflict"));
            wires[0] = QJsonArray{"uno.D2", "sw.A"};
            wires[4] = QJsonArray{"uno.D13", "r1.1"};
            wires.removeAt(3);
            wires.removeAt(2);
            sketch.circuit["wires"] = wires;
            for (auto key : {"parts", "layout"}) {
                auto obj = sketch.circuit[key].toObject();
                obj.remove("r2");
                sketch.circuit[key] = obj;
            }
            w.install(sketch);
            run(w, true);
            CHECK(w.logs->toPlainText().contains("Floating input"));
        } else
            c->endPanel();
        CHECK(!c->active() && !b->light.has_value() && !w.dirty);
        if (!live) {
            auto parts = sketch.circuit["parts"].toObject();
            parts["sw"] = "Switch";
            sketch.circuit["parts"] = parts;
            w.install(sketch);
            c->beginPanel();
            QTest::mouseClick(b, Qt::LeftButton, {}, pos);
            CHECK(c->command() == 4);
            QTest::mouseClick(b, Qt::LeftButton, {}, pos);
            CHECK(c->command() == 0);
            c->endPanel();
        }
    }
    static void groups() {
        Circuit c;
        c.changed = [] {};
        c.load(QJsonDocument::fromJson(R"({
            "version":2,"parts":{"uno":"Uno Rev3","a":"Resistor","b":"Resistor","c":"LED","d":"LED"},
            "layout":{"uno":[20,20],"a":[240,50],"b":[450,50],"c":[240,240],"d":[450,240]},
            "properties":{"a":{"ohms":220},"b":{"ohms":330},"d":{"color":"blue"}},
            "wires":[["uno.D3","a.1"],["a.2","b.1"],["b.2","c.A"]]
        })")
                   .object());
        c.resize(1080, 720);
        c.show();
        c.activateWindow();
        CHECK(QTest::qWaitForWindowActive(&c, 2000));
        auto b = c.board;
        b->setFocus();
        auto at = [&](QPointF p) { return b->transform().map(p).toPoint(); };
        auto center = [&](const QString &id) { return at(b->shapes.value(id).pose.map(QPointF())); };
        auto click = [&](const QString &id, Qt::KeyboardModifiers mods = {}) {
            QTest::mouseClick(b, Qt::LeftButton, mods, center(id));
        };
        const auto original = c.graph();
        CHECK(!c.freeMode->isChecked());
        click("a");
        CHECK(c.graph() == original);
        c.palette->setCurrentItem(c.palette->findItems("Ground", Qt::MatchExactly).first());
        c.addPart();
        const auto autoCenter = b->shapes.value("GND1").pose.map(QPointF());
        CHECK(b->shapes.contains("GND1") && b->placed(autoCenter) == autoCenter);
        c.undo->click();
        c.freeMode->click();
        c.addPart(QPointF(467, 179));
        CHECK(b->shapes.value("GND1").pose.map(QPointF()) == QPointF(467, 179));
        c.undo->click();
        c.freeMode->click();
        c.palette->setCurrentItem(c.palette->findItems("Inductor", Qt::MatchExactly).first());
        c.addPart();
        CHECK(b->catalog.contains("L1"));
        c.undo->click();
        CHECK(c.graph() == original);
        b->resetView(); // Keyboard placement can pan to an empty slot.
        b->setFocus();
        auto first = at({620, 160}), last = at({225, 28});
        QTest::mousePress(b, Qt::LeftButton, {}, first);
        QTest::mouseMove(b, last);
        CHECK(!b->marquee.isEmpty());
        QTest::mouseRelease(b, Qt::LeftButton, {}, last);
        const QSet<QString> resistors{"a", "b"};
        CHECK(b->selection == resistors && b->marquee.isEmpty() && b->pan.isNull());
        CHECK(c.value->currentText().isEmpty() && c.value->lineEdit()->placeholderText() == "Mixed");
        c.value->setEditText("4.7k");
        QTest::keyClick(c.value->lineEdit(), Qt::Key_Return);
        for (const auto &id : resistors)
            CHECK(c.graph()["properties"].toObject()[id].toObject()["ohms"] == 4700);
        CHECK(c.history.size() == 1 && b->selection == resistors);
        c.undo->click();
        CHECK(c.graph() == original);
        click("c", Qt::ControlModifier);
        CHECK(b->selection.size() == 3 && c.value->isHidden());
        click("c", Qt::ShiftModifier);
        CHECK(b->selection == resistors);
        const auto from = center("a"), to = from + QPoint(29, 34);
        const auto oldPin = b->pin("b.1");
        QTest::mousePress(b, Qt::LeftButton, {}, from);
        QTest::mouseMove(b, to);
        QTest::keyClick(b, Qt::Key_R);
        CHECK(c.graph() == original && b->angleOf("a") == 90 && b->angleOf("b") == 90);
        CHECK(b->pin("b.1") != oldPin && b->selection == resistors);
        QTest::mouseRelease(b, Qt::LeftButton, {}, to);
        const auto moved = c.graph();
        CHECK(c.history.size() == 1 && moved["rotations"].toObject().size() == 2);
        auto layout = moved["layout"].toObject();
        CHECK(layout["a"] != original["layout"].toObject()["a"]);
        auto pointOf = [](QJsonValue v) { return QPoint(v.toArray()[0].toInt(), v.toArray()[1].toInt()); };
        auto aligned = [&](QString id) {
            auto p = b->shapes.value(id).pose.map(QPointF()).toPoint();
            return p.x() % 20 == 0 && p.y() % 20 == 0;
        };
        CHECK(aligned("a"));
        CHECK(pointOf(layout["b"]) - pointOf(layout["a"]) == QPoint(210, 0));
        QTest::keyClick(b, Qt::Key_C, Qt::ControlModifier);
        QTest::keyClick(b, Qt::Key_V, Qt::ControlModifier);
        const auto duplicated = c.graph();
        CHECK(duplicated["parts"].toObject().size() == 7 && duplicated["wires"].toArray().size() == 4);
        CHECK(duplicated["wires"].toArray().contains(QJsonArray{"R1.2", "R2.1"}));
        CHECK(duplicated["rotations"].toObject()["R2"] == 90);
        CHECK(aligned("R1") && !b->body("R1").intersects(b->body("a")));
        CHECK(duplicated["properties"].toObject()["R1"].toObject()["ohms"] == 220);
        CHECK(b->selection == QSet<QString>({"R1", "R2"}));
        QTest::keyClick(b, Qt::Key_Delete);
        CHECK(c.graph() == moved && b->selection.isEmpty());
        c.undo->click();
        CHECK(c.graph() == duplicated);
        c.undo->click();
        c.undo->click();
        CHECK(c.graph() == original);
        click("c");
        click("d", Qt::ShiftModifier);
        CHECK(c.value->currentText().isEmpty());
        c.value->setCurrentIndex(c.value->findText("Green"));
        c.value->activated(c.value->currentIndex());
        for (const auto &id : {"c", "d"})
            CHECK(c.graph()["properties"].toObject()[id].toObject()["color"] == "green");
        click("a");
        CHECK(b->selection == QSet<QString>{"a"});
        click("b", Qt::ControlModifier);
        CHECK(b->selection == resistors);
        QTest::mouseClick(b, Qt::LeftButton, {}, last);
        CHECK(b->selection.isEmpty());
        QTest::mousePress(b, Qt::MiddleButton, {}, last);
        QTest::mouseRelease(b, Qt::MiddleButton, {}, last + QPoint(16, 12));
        CHECK(b->pan == QPointF(16, 12));
        const auto panStart = center("a");
        const auto unchanged = c.graph();
        QTest::keyPress(b, Qt::Key_Space);
        QTest::mousePress(b, Qt::LeftButton, {}, panStart);
        QTest::mouseMove(b, panStart + QPoint(8, 4));
        CHECK(b->pan == QPointF(24, 16));
        QTest::keyRelease(b, Qt::Key_Space);
        QTest::mouseRelease(b, Qt::LeftButton, {}, panStart - QPoint(16, 12));
        CHECK(!b->moving && b->pan.isNull() && b->selection.isEmpty() && c.graph() == unchanged);

        const auto anchor = b->transform().inverted().map(QPointF(panStart));
        QWheelEvent wheel(panStart, b->mapToGlobal(panStart), {}, {0, 120}, Qt::NoButton, Qt::NoModifier,
                          Qt::NoScrollPhase, false);
        for (int i = 0; i < 30; ++i)
            QApplication::sendEvent(b, &wheel);
        CHECK(qFuzzyCompare(b->transform().m11(), 2.5));
        CHECK(QLineF(b->transform().map(anchor), panStart).length() < 0.001);
        // Pan the original drawing completely offscreen. Dots still reach both edges.
        b->pan = QPointF(5000, 5000);
        QImage background(b->size(), QImage::Format_RGB32);
        b->render(&background);
        for (const auto corner : {QPoint(0, 0), QPoint(b->width() - 51, b->height() - 51)}) {
            int dots = 0;
            for (int y = 0; y < 51; ++y)
                for (int x = 0; x < 51; ++x)
                    dots += background.pixelColor(corner + QPoint(x, y)) == QColor("#43464b");
            CHECK(dots > 0);
        }
        b->resetView();
        QTest::keyClick(b, Qt::Key_A, Qt::ControlModifier);
        CHECK(b->selection.size() == 5);
        const auto all = c.graph();
        const auto paths = b->routes;
        const auto grabbed = center("a");
        QTest::mousePress(b, Qt::LeftButton, {}, grabbed);
        QTest::mouseMove(b, grabbed + QPoint(20, 30));
        for (int i = 0; i < paths.size(); ++i)
            CHECK(b->routes[i] == paths[i].translated(b->delta.toPoint()));
        c.cancelWire();
        QTest::mouseRelease(b, Qt::LeftButton, {}, grabbed + QPoint(20, 30));
        CHECK(c.graph() == all && b->routes == paths);
        QTest::mousePress(b, Qt::LeftButton, {}, center("a"));
        QTest::keyClick(b, Qt::Key_R);
        QTest::mouseRelease(b, Qt::LeftButton, {}, QPoint(8000, 200));
        CHECK(c.graph() == all && b->angleOf("a") == 0 && b->selection.size() == 5);
        QTest::keyClick(b, Qt::Key_X, Qt::ControlModifier);
        CHECK(c.graph()["parts"].toObject().size() == 1 && b->catalog.contains("uno"));
        QTest::keyClick(b, Qt::Key_V, Qt::ControlModifier);
        CHECK(c.graph()["parts"].toObject().size() == 5 && c.graph()["wires"].toArray().size() == 2);
        c.load(QJsonDocument::fromJson(R"({
            "version":2,"parts":{"uno":"Uno Rev3","a":"Capacitor","b":"Capacitor"},
            "layout":{"uno":[20,20],"a":[240,50],"b":[450,50]},
            "properties":{"a":{"picofarads":1000},"b":{"picofarads":2200}},"wires":[]
        })")
                   .object());
        click("a");
        click("b", Qt::ShiftModifier);
        const auto capacitors = c.graph();
        c.value->setEditText("-1");
        c.changeValue();
        CHECK(c.graph() == capacitors && c.history.isEmpty());
        c.value->setEditText("2.2uF");
        c.changeValue();
        for (const auto &id : {"a", "b"})
            CHECK(c.graph()["properties"].toObject()[id].toObject()["picofarads"] == 2200000);
    }
    static void labels() {
        Circuit c;
        c.changed = [] {};
        c.load(QJsonDocument::fromJson(R"({
            "version":2,"parts":{"uno":"Uno Rev3","a":"Resistor","b":"LED"},
            "layout":{"uno":[20,20],"a":[240,50],"b":[240,240]},
            "properties":{"a":{"ohms":220}},
            "rotations":{"a":90},
            "wires":[["uno.D3","a.1"],["a.2","b.A"]]
        })")
                   .object());
        c.resize(1080, 720);
        c.show();
        c.activateWindow();
        CHECK(QTest::qWaitForWindowActive(&c, 2000));
        auto b = c.board;
        b->setFocus();
        auto at = [&](const QString &id, bool valuePart) {
            const auto &shape = b->shapes.value(id);
            return b->transform().mapRect(valuePart ? shape.valueBox : shape.idBox).center().toPoint();
        };
        auto edit = [&] { return static_cast<ValueEdit *>(c.captionEdit); };
        const auto original = c.graph();

        // A double click on the value opens an inline field with the stored form.
        QTest::mouseDClick(b, Qt::LeftButton, {}, at("a", true));
        CHECK(c.captionEdit->isVisible() && c.captionEdit->text() == "220 Ω");
        CHECK(c.captionEdit->hasFocus());
        edit()->setText("nonsense");
        CHECK(edit()->suffixHint().isEmpty() && edit()->conversionHint().isEmpty());
        QTest::keyClick(c.captionEdit, Qt::Key_Return);
        CHECK(!c.captionEdit->isVisible() && c.graph() == original);
        CHECK(c.message->text().contains("whole Ω"));
        QTest::mouseDClick(b, Qt::LeftButton, {}, at("a", true));
        edit()->setText("4700");
        CHECK(edit()->suffixHint() == " Ω" && edit()->conversionHint() == "4.7 kΩ");
        QTest::keyClick(c.captionEdit, Qt::Key_Return);
        CHECK(c.graph()["properties"].toObject()["a"].toObject()["ohms"] == 4700);
        QTest::mouseDClick(b, Qt::LeftButton, {}, at("b", true));
        CHECK(c.captionEdit->text() == "Red");
        edit()->setText("green");
        QTest::keyClick(c.captionEdit, Qt::Key_Return);
        CHECK(c.graph()["properties"].toObject()["b"].toObject()["color"] == "green");

        // The name half renames every reference in one undoable edit.
        QTest::mouseDClick(b, Qt::LeftButton, {}, at("a", false));
        CHECK(c.captionEdit->text() == "a");
        edit()->setText("R100000");
        QTest::keyClick(c.captionEdit, Qt::Key_Return);
        const auto renamed = c.graph();
        CHECK(!renamed["parts"].toObject().contains("a"));
        CHECK(renamed["parts"].toObject()["R100000"] == "Resistor");
        CHECK(renamed["layout"].toObject().contains("R100000"));
        CHECK(renamed["properties"].toObject()["R100000"].toObject()["ohms"] == 4700);
        CHECK(renamed["rotations"].toObject()["R100000"] == 90);
        CHECK(renamed["wires"].toArray().contains(QJsonArray{"R100000.2", "b.A"}));
        CHECK(b->selection == QSet<QString>{"R100000"} && b->shapes.contains("R100000"));
        CHECK(c.instances->currentData().toString() == "R100000" && c.value->currentText() == "4.7 kΩ");

        // Reserved, duplicate and malformed names are refused without changes.
        for (const auto &name : {"uno", "b", "R 1", "R100000"}) {
            QTest::mouseDClick(b, Qt::LeftButton, {}, at("R100000", false));
            edit()->setText(name);
            QTest::keyClick(c.captionEdit, Qt::Key_Return);
            CHECK(c.graph() == renamed);
        }
        QTest::mouseDClick(b, Qt::LeftButton, {}, at("R100000", false));
        edit()->setText("Q1");
        QTest::keyClick(c.captionEdit, Qt::Key_Escape);
        CHECK(!c.captionEdit->isVisible() && c.graph() == renamed);
        c.undo->click();
        c.undo->click();
        c.undo->click();
        CHECK(c.graph() == original);
    }

    static void routing() {
        // A single dogleg cannot weave through both offset gaps.
        const QList<QRectF> obstacles{{70, -180, 40, 215}, {170, -35, 40, 215}, {270, -180, 40, 215}};
        const Routing::Port left{{0, 0}, {1, 0}}, right{{380, 0}, {-1, 0}};
        CHECK(Routing::route(left, {{18, 0}, {-1, 0}}, {}, {}).size() == 2);
        const auto weave = Routing::route(left, right, obstacles, {});
        CHECK(weave.size() >= 8);
        for (const auto &box : obstacles)
            CHECK(!Routing::intersects(weave, box));
        const QList<QRectF> middle{{120, -50, 140, 100}};
        const auto above = Routing::route(left, right, middle, {});
        // The central barrier extends beyond both edges of the local
        // preview grid. The full search must recover a clear detour.
        const QList<QPolygonF> distant(40, QPolygonF{{0, 500}, {380, 500}});
        const auto detour = Routing::route(left, right, middle, distant, {}, {}, true);
        CHECK(detour.size() >= 4 && !Routing::intersects(detour, middle.first()));
        const QPolygonF innerLane{{70, 0}, {310, 0}};
        const auto lane =
            Routing::route(left, right, {}, distant + QList<QPolygonF>{innerLane}, {}, {}, true);
        CHECK(lane.size() >= 4 && !Routing::intersects(lane, QRectF(80, -11, 220, 22)));
        auto near = left;
        near.point.ry() += above[2].y() < 0 ? 2 : -2;
        const auto shifted = Routing::route(near, right, middle, {}, above);
        CHECK(shifted[2].y() == above[2].y());
        CHECK(!Routing::intersects(shifted, middle.first()));
        // Two connections folding back to the same edge need distinct lanes.
        const auto inner = Routing::route(left, {{0, 100}, {1, 0}}, {}, {});
        const auto outer = Routing::route({{0, -30}, {1, 0}}, {{0, 130}, {1, 0}}, {}, {inner});
        CHECK(outer[1].x() >= inner[1].x() + 12);

        Circuit c;
        c.changed = [] {};
        const auto plan = QJsonDocument::fromJson(R"({
            "version":2,
            "parts":{"uno":"Uno Rev3","p1":"Resistor","p2":"LED","p3":"Capacitor"},
            "properties":{"p3":{"picofarads":100000}},
            "layout":{"uno":[90,40],"p1":[515,30],"p2":[477,302],"p3":[438,138]},
            "wires":[["uno.GND","p1.1"],["p1.2","p2.K"],["uno.D5","p2.A"],
                     ["uno.D5","p3.1"],["p3.2","p1.1"],["uno.D0","p1.2"],["uno.D13","uno.D1"]]
        })")
                              .object();
        c.load(plan);
        c.freeMode->click(); // Exercise exact sub-grid routing changes.
        auto b = c.board;
        c.resize(1080, 720);
        c.show();
        QTest::qWait(10);
        b->zoom = 1;
        const auto original = c.graph();
        const auto wires = original["wires"].toArray();
        auto verify = [&] {
            CHECK(b->routes.size() == wires.size());
            for (int i = 0; i < wires.size(); ++i) {
                const auto pair = wires[i].toArray();
                const auto &route = b->routes[i];
                CHECK(route.first() == b->pin(pair[0].toString()));
                CHECK(route.last() == b->pin(pair[1].toString()));
                for (int k = 1; k < route.size(); ++k)
                    CHECK((route[k].x() == route[k - 1].x()) != (route[k].y() == route[k - 1].y()));
                for (const auto &shape : std::as_const(b->shapes)) {
                    CHECK(!Routing::intersects(route, shape.bounds.adjusted(1, 1, -1, -1)));
                    CHECK(!Routing::intersects(route, shape.captionBox));
                }
            }
        };
        verify();
        auto capture = [&](const QString &name) {
            if (qEnvironmentVariableIsSet("M4_ROUTING_SNAPSHOT"))
                CHECK(b->grab().save(qEnvironmentVariable("M4_ROUTING_SNAPSHOT") + name + ".png"));
        };
        CHECK(b->branches.size() == 3 && b->branches.contains("p1.1") && b->branches.contains("p1.2") &&
              b->branches.contains("uno.D5"));
        capture("wiring");
        const auto center = (b->pin("p1.1") + b->pin("p1.2")) / 2;
        CHECK(b->pin("p1.2") - center == QPointF(40, 0));
        const auto at = b->transform().map(center).toPoint();
        QTest::mousePress(b, Qt::LeftButton, {}, at);
        auto before = b->routes;
        QTest::mouseMove(b, at + QPoint(3, 2));
        CHECK(b->delta == (QPointF(3, 2) / b->transform().m11()).toPoint());
        verify();
        CHECK(before != b->routes);
        for (int i = 0; i < wires.size(); ++i) {
            const auto pair = wires[i].toArray();
            if (b->routes[i].size() != before[i].size())
                qWarning() << pair << before[i] << b->routes[i];
            CHECK(b->routes[i].size() == before[i].size());
            for (int k = 0; k < before[i].size(); ++k)
                CHECK((b->routes[i][k] - before[i][k]).manhattanLength() <= 6);
            if (!pair.contains("p1.1") && !pair.contains("p1.2"))
                CHECK(b->routes[i] == before[i]);
        }
        const auto dragged = b->routes;
        QTest::mouseRelease(b, Qt::LeftButton, {}, at + QPoint(3, 2));
        CHECK(b->routes == dragged);
        c.undo->click();
        CHECK(c.graph() == original);
        QTest::mousePress(b, Qt::LeftButton, {}, at);
        QTest::mouseRelease(b, Qt::LeftButton, {}, at + QPoint(7000, 0));
        CHECK(c.graph() == original && b->routes == before);
        verify();
        CHECK(c.rotate->isEnabled());
        c.rotate->click();
        CHECK(b->pin("p1.2") == center + QPointF(0, 40));
        CHECK(b->pinAt(b->pin("p1.1")) == "p1.1");
        CHECK(c.graph()["wires"] == original["wires"]);
        verify();
        capture("rotated");
        for (int i = 0; i < 3; ++i)
            c.rotate->click();
        CHECK(c.graph() == original);
        c.instances->setCurrentIndex(c.instances->findData("uno"));
        CHECK(!c.remove->isEnabled());
        c.rotate->click();
        for (auto pin : b->catalog["uno"].toArray()) {
            const auto name = "uno." + pin.toString();
            CHECK(b->pinAt(b->pin(name)) == name);
        }
        b->pan = {50, 0};
        capture("module");

        // A disconnected part can still push a stationary wire aside. Check
        // caption-only and body obstructions, then leave no detour behind.
        c.load(QJsonDocument::fromJson(R"({
            "version":2,"parts":{"uno":"Uno Rev3","r1":"Resistor","r2":"Resistor","r3":"Resistor"},
            "layout":{"uno":[10,10],"r1":[200,110],"r2":[600,110],"r3":[400,270]},
            "wires":[["r1.2","r2.1"]]
        })")
                   .object());
        b->pan = {};
        const auto straight = b->routes;
        CHECK(straight.size() == 1 && straight.first().size() == 2);
        const auto handle = b->transform().map(b->shapes.value("r3").pose.map(QPointF())).toPoint();
        QTest::mousePress(b, Qt::LeftButton, {}, handle);
        for (int dy : {-120, -160, -40}) {
            const auto pos = handle + QPoint(0, qRound(dy * b->transform().m11()));
            QTest::mouseMove(b, pos);
            const auto shape = b->shapes.value("r3");
            CHECK(Routing::intersects(straight.first(), shape.captionBox) == (dy == -120));
            CHECK(Routing::intersects(straight.first(), shape.bounds) == (dy == -160));
            CHECK(!Routing::intersects(b->routes.first(), shape.captionBox));
            CHECK(!Routing::intersects(b->routes.first(), shape.bounds));
            CHECK((b->routes == straight) == (dy == -40));
        }
        QTest::mouseRelease(b, Qt::LeftButton, {}, handle);
        CHECK(b->routes == straight);

        // Two elbows retained from earlier drags approach the same resistor
        // pin four units apart. They should form a single T at the lower pin row.
        c.load(QJsonDocument::fromJson(R"({
            "version":2,"parts":{"uno":"Uno Rev3","p1":"Resistor"},
            "layout":{"uno":[60,20],"p1":[348,179]},
            "wires":[["uno.GND","p1.1"],["uno.3V3","p1.1"],["uno.D3","p1.2"]]
        })")
                   .object());
        b->pan = {};
        const auto end = b->pin("p1.1");
        const auto ground = b->pin("uno.GND"), rail = b->pin("uno.3V3");
        const auto connected = c.graph();
        const auto terminal = b->transform().map(end).toPoint();
        QTest::mouseClick(b, Qt::RightButton, {}, terminal);
        CHECK(c.graph()["wires"].toArray() == QJsonArray({QJsonArray{"p1.2", "uno.D3"}}));
        QTest::mouseClick(b, Qt::RightButton, {}, terminal);
        c.undo->click();
        CHECK(c.graph() == connected);
        // Loading canonicalizes both wire order and endpoint order.
        CHECK(b->routes[0].first() == end && b->routes[0].last() == rail);
        CHECK(b->routes[1].first() == end && b->routes[1].last() == ground);
        b->routes[0] = {end, {301, end.y()}, {301, rail.y()}, rail};
        b->routes[1] = {end, {305, end.y()}, {305, ground.y()}, ground};
        b->routeWires();
        capture("spacing");
        CHECK(b->routes[0].size() == 4 && b->routes[1].size() == 4);
        CHECK(b->routes[0][1] == b->routes[1][1]);
        CHECK(b->branches.value("p1.1") == b->routes[0][2]);

        // Branches approaching the same horizontal run from opposite sides
        // have no parallel overlap, but their junction dots still need room.
        c.load(QJsonDocument::fromJson(R"({
            "version":2,"parts":{"uno":"Uno Rev3","p1":"Resistor"},
            "layout":{"uno":[60,20],"p1":[456,154]},
            "wires":[["uno.5V","p1.1"],["uno.D13","p1.1"],["uno.D3","p1.1"],["uno.D0","p1.2"]]
        })")
                   .object());
        const auto common = b->pin("p1.1");
        for (auto &path : b->routes) {
            if (path.first() != common)
                continue;
            const auto pin = path.last();
            const double x = pin == b->pin("uno.D3") ? 363 : pin == b->pin("uno.5V") ? 368 : 356;
            path = {common, {x, common.y()}, {x, pin.y()}, pin};
        }
        b->routeWires();
        capture("junctions");
        const auto dots = b->branches.values("p1.1");
        CHECK(dots.size() == 1 || (dots.size() == 2 && QLineF(dots[0], dots[1]).length() >= 12));

        // Drag the resistor away from D1. Both free elbows should track
        // their midpoints before any unrelated edit triggers a fresh route.
        c.load(QJsonDocument::fromJson(R"({
            "version":2,"parts":{"uno":"Uno Rev3","p1":"Resistor","p2":"LED"},
            "layout":{"uno":[20,20],"p1":[171,170],"p2":[502,195]},
            "wires":[["uno.D1","p1.1"],["p1.2","p2.A"],["p2.K","uno.GND"]]
        })")
                   .object());
        b->zoom = 1;
        const auto grab = b->transform().map(b->shapes.value("p1").pose.map(QPointF())).toPoint();
        QTest::mousePress(b, Qt::LeftButton, {}, grab);
        for (int dx : {40, 100, 171}) {
            QTest::mouseMove(b, grab + QPoint(dx, 0));
            for (int i : {0, 1}) {
                const auto &path = b->routes.at(i);
                CHECK(path.size() == 4);
                CHECK(path[1].x() == (path.first().x() + path.last().x()) / 2);
            }
        }
        const auto preview = b->routes;
        QTest::mouseRelease(b, Qt::LeftButton, {}, grab + QPoint(171, 0));
        CHECK(b->routes == preview);
        capture("centered");
        c.palette->setCurrentItem(c.palette->findItems("Capacitor", Qt::MatchExactly).first());
        c.addPart(QPointF(385, 317));
        CHECK(b->catalog.contains("C1") && b->routes == preview);

        c.load(QJsonDocument::fromJson(R"({
            "version":2,"parts":{"uno":"Uno Rev3","p1":"LED"},
            "layout":{"uno":[20,20],"p1":[310,170]},
            "wires":[["uno.5V","p1.A"],["uno.D0","p1.K"]]
        })")
                   .object());
        b->zoom = 1;
        c.freeMode->click(); // Preserve the exact two-lane regression geometry.
        const auto led = b->transform().map(b->shapes.value("p1").pose.map(QPointF())).toPoint();
        const auto drop = led + QPoint(169, 6);
        QTest::mousePress(b, Qt::LeftButton, {}, led);
        QTest::mouseMove(b, drop);
        const auto movedLed = b->routes;
        QTest::mouseRelease(b, Qt::LeftButton, {}, drop);
        CHECK(b->routes == movedLed);
        capture("led");
        // D0 takes the inner lane under the LED. The 5V wire clears
        // it by one pitch, just as it does on a freshly opened plan.
        CHECK(movedLed[1].size() == 6 && movedLed[0].size() == 4);
        CHECK(movedLed[0][1].x() == movedLed[1][3].x() + 12);
        c.palette->setCurrentItem(c.palette->findItems("Resistor", Qt::MatchExactly).first());
        c.addPart(QPointF(432, 352));
        CHECK(b->catalog.contains("R1") && b->routes == movedLed);
        c.load(c.graph());
        CHECK(b->routes == movedLed);
        // An actual obstruction must still force a new path.
        c.addPart((movedLed[0][1] + movedLed[0][2]) / 2);
        CHECK(b->catalog.contains("R2") && b->routes != movedLed);
        for (const auto &path : std::as_const(b->routes))
            CHECK(!Routing::intersects(path, b->shapes.value("R2").bounds));
    }
    static void kit(const QString &root, bool live) {
        Window w(root);
        w.show();
        w.install(fixture("Kit"));
        QTest::qWait(60);
        auto c = w.circuit;
        CHECK(c->isVisible() && c->issue().isEmpty());
        CHECK(c->palette->isVisible() && c->palette->count() == 14);
        bool presets = false, newCircuit = false;
        for (auto button : c->findChildren<QPushButton *>()) {
            presets = presets || button->text() == "Blank" || button->text() == "Example";
            newCircuit = newCircuit || button->text() == "New circuit";
        }
        CHECK(!newCircuit && !presets);
        CHECK(w.sidebar->x() < c->mapTo(&w, QPoint()).x());
        auto menus = w.findChild<QMenuBar *>();
        auto file = menus->actions().first();
        CHECK(file->menu()->actions()[0]->text() == "New sketch");
        CHECK(file->menu()->actions()[1]->text() == "New circuit");
        w.activateWindow();
        c->board->setFocus();
        QTest::mouseClick(menus, Qt::LeftButton, Qt::NoModifier, menus->actionGeometry(file).center());
        CHECK(file->menu()->isVisible());
        QTest::keyClick(file->menu(), Qt::Key_Escape);
        QTest::keyClick(menus, Qt::Key_Escape);
        CHECK(!menus->hasFocus());
        if (qEnvironmentVariableIsSet("M4_KIT_SNAPSHOT"))
            CHECK(w.grab().save(qEnvironmentVariable("M4_KIT_SNAPSHOT")));
        w.switchView->click();
        CHECK(!c->palette->isVisible() && w.sidebar->tabBar()->isVisible() && w.tree->isVisible());
        w.agentToggle->click();
        CHECK(w.sidebar->x() < w.tabs->mapTo(&w, QPoint()).x());
        w.switchView->click();
        CHECK(c->palette->isVisible() && w.sidebar->tabBar()->isVisible());
        CHECK(!w.agent->isVisible() && !w.agentToggle->isChecked());
        w.agentToggle->click();
        QTest::qWait(20);
        CHECK(w.agent->isVisible() && w.agentToggle->isChecked());
        w.agentToggle->click();
        QTest::qWait(20);
        const auto togglePosition = w.sidebarToggle->mapTo(&w, QPoint());
        const int canvasWidth = c->width();
        QTest::mouseClick(w.sidebarToggle, Qt::LeftButton);
        QTest::qWait(20);
        CHECK(!w.sidebar->isVisible() && !c->palette->isVisible() && c->width() > canvasWidth);
        CHECK(w.sidebarToggle->isVisible() && w.sidebarToggle->mapTo(&w, QPoint()) == togglePosition);
        QTest::mouseClick(c->board, Qt::LeftButton, {},
                          c->board->transform().map(c->board->body("r1").center()).toPoint());
        CHECK(!w.sidebar->isVisible());
        w.switchView->click();
        CHECK(!w.sidebar->isVisible() && !w.sidebarToggle->isChecked());
        w.switchView->click();
        CHECK(!w.sidebar->isVisible());
        QTest::mouseClick(w.sidebarToggle, Qt::LeftButton);
        QTest::qWait(20);
        CHECK(c->palette->isVisible() && w.sidebar->isVisible() && c->width() == canvasWidth);
        auto original = c->graph();
        auto b = c->board;
        auto click = [&](QString pin) {
            QTest::mouseClick(b, Qt::LeftButton, {}, b->transform().map(b->pin(pin)).toPoint());
        };
        click("r1.1");
        click("uno.D13");
        CHECK(!c->issue().isEmpty());
        w.run->click();
        CHECK(!w.control);
        c->undo->click();
        CHECK(c->graph() == original);
        for (auto button : c->findChildren<QPushButton *>())
            if (button->text() == "Clear wires")
                button->click();
        CHECK(c->graph()["wires"].toArray().isEmpty());
        for (auto v : original["wires"].toArray()) {
            auto wire = v.toArray();
            click(wire[1].toString());
            click(wire[0].toString());
        }
        CHECK(c->graph() == original);
        auto pos = b->transform().map(b->body("sw").center()).toPoint();
        QTest::mousePress(b, Qt::LeftButton, {}, pos);
        QTest::mouseRelease(b, Qt::LeftButton, {}, pos + QPoint(14, 10));
        CHECK(c->graph() != original && c->issue().isEmpty());
        dialog("Kit");
        CHECK(w.save());
        auto disk = w.book.open("Kit");
        CHECK(disk.circuit == c->graph());
        w.install(disk);
        if (!live) {
            c->instances->setCurrentIndex(c->instances->findData("r2"));
            CHECK(c->value->currentText() == "10 kΩ");
            c->value->setEditText("2.2k");
            QTest::keyClick(c->value->lineEdit(), Qt::Key_Return);
            CHECK(c->graph()["version"] == 2 &&
                  c->graph()["properties"].toObject()["r2"].toObject()["ohms"] == 2200);
            c->undo->click();
            CHECK(c->graph() == disk.circuit);
            c->palette->setFocus();
            QTest::keyClick(c->palette, Qt::Key_Return);
            CHECK(c->graph()["version"] == 2 && c->graph()["wires"] == disk.circuit["wires"]);
            c->undo->click();
            CHECK(c->graph() == disk.circuit && c->issue().isEmpty());
            CHECK(w.save());
            w.change(true, true);
            QTest::qWait(60);
            CHECK(c->graph()["parts"].toObject().size() == 1 && !c->remove->isEnabled());
            CHECK(w.editor()->toPlainText().contains("void setup()"));
            auto choose = [&](QString kind) {
                auto matches = c->palette->findItems(kind, Qt::MatchExactly);
                CHECK(matches.size() == 1);
                c->palette->setCurrentItem(matches.first());
                c->palette->scrollToItem(matches.first());
            };
            w.activateWindow();
            c->palette->setFocus();
            QTest::qWait(40);
            choose("Resistor");
            auto viewport = c->palette->viewport();
            auto start = c->palette->visualItemRect(c->palette->currentItem()).center();
            CHECK(b->zoom == Board::defaultZoom && b->zoom < 1 && b->pan.isNull());
            b->zoom = 1.25;
            b->pan = QPointF(24, -8);
            const QPoint target = b->transform().map(QPointF(454, 135)).toPoint();
            const auto destination = viewport->mapFromGlobal(b->mapToGlobal(target));
            QTest::mousePress(viewport, Qt::LeftButton, {}, start);
            QTest::mouseMove(viewport, destination);
            CHECK(b->previewKind == "Resistor" && b->previewPoint == QPointF(460, 140));
            QTest::keyClick(c->palette, Qt::Key_R);
            CHECK(b->previewAngle == 90);
            QTest::keyClick(c->palette, Qt::Key_Escape);
            QTest::mouseRelease(viewport, Qt::LeftButton, {}, destination);
            CHECK(b->previewKind.isEmpty() && c->graph()["parts"].toObject().size() == 1);
            QTest::mousePress(viewport, Qt::LeftButton, {}, start);
            QTest::mouseMove(viewport, destination);
            CHECK(b->previewAngle == 0);
            QTest::keyClick(c->palette, Qt::Key_R);
            QTest::mouseRelease(viewport, Qt::LeftButton, {}, destination);
            CHECK(c->graph()["rotations"].toObject()["R1"] == 90);
            c->undo->click();
            CHECK(c->graph()["parts"].toObject().size() == 1);
            QTest::mousePress(viewport, Qt::LeftButton, {}, start);
            QTest::mouseMove(viewport, destination);
            QTest::mouseRelease(viewport, Qt::LeftButton, {}, destination);
            for (auto button : c->findChildren<QPushButton *>())
                if (button->text() == "Reset view")
                    button->click();
            CHECK(b->zoom == Board::defaultZoom && b->pan.isNull());
            CHECK(c->graph()["parts"].toObject()["R1"] == "Resistor");
            CHECK((b->pin("R1.1") + b->pin("R1.2")) / 2 == QPointF(460, 140));
            CHECK(c->value->isVisible());
            auto edit = static_cast<ValueEdit *>(c->value->lineEdit());
            CHECK(edit);
            CHECK(edit->completer() == nullptr);
            edit->setFocus();
            edit->selectAll();
            QTest::keyClicks(c->value, "4700");
            CHECK(edit->text() == "4700" && edit->suffixHint() == " Ω" && edit->conversionHint() == "4.7 kΩ");
            edit->setText("4700");
            CHECK(edit->suffixHint() == " Ω" && edit->conversionHint() == "4.7 kΩ");
            edit->setText("470");
            CHECK(edit->suffixHint() == " Ω" && edit->conversionHint().isEmpty());
            edit->setText("4.7k");
            CHECK(edit->suffixHint().isEmpty() && edit->conversionHint().isEmpty());
            edit->setText("0.001 MΩ");
            CHECK(edit->suffixHint().isEmpty() && edit->conversionHint() == "1 kΩ");
            edit->setText("4700k");
            CHECK(edit->suffixHint().isEmpty() && edit->conversionHint() == "4.7 MΩ");
            if (qEnvironmentVariableIsSet("M4_HINTS_SNAPSHOT")) {
                edit->setText("4700");
                CHECK(w.grab().save(qEnvironmentVariable("M4_HINTS_SNAPSHOT")));
            }
            auto setValue = [&](QString text) {
                auto edit = c->value->lineEdit();
                edit->setFocus();
                edit->selectAll();
                QTest::keyClicks(edit, text);
                QTest::keyClick(edit, Qt::Key_Return);
            };
            setValue("4.7k");
            CHECK(c->graph()["properties"].toObject()["R1"].toObject()["ohms"] == 4700);
            auto configured = c->graph();
            setValue("-1");
            CHECK(c->graph() == configured && c->value->currentText() == "4.7 kΩ");
            choose("LED");
            QTest::keyClick(c->palette, Qt::Key_Return);
            CHECK(c->value->currentText() == "Red");
            QTest::keyClick(c->value, Qt::Key_Down);
            CHECK(c->graph()["properties"].toObject()["D1"].toObject()["color"] == "green");
            click("R1.2");
            click("D1.A");
            QTest::mouseClick(b, Qt::LeftButton, {}, b->transform().map(b->body("R1").center()).toPoint());
            CHECK(c->instances->currentData() == "R1" && c->value->currentText() == "4.7 kΩ");
            setValue("220");
            CHECK(c->graph()["wires"].toArray().size() == 1);
            c->undo->click();
            CHECK(c->value->currentText() == "4.7 kΩ");
            b->setFocus();
            QTest::keyClick(b, Qt::Key_R);
            CHECK(c->graph()["rotations"].toObject()["R1"] == 90);
            c->value->setFocus();
            c->value->setEditText("6.8k");
            dialog("Custom");
            CHECK(w.save());
            CHECK(c->graph()["properties"].toObject()["R1"].toObject()["ohms"] == 6800);
            auto saved = c->graph();
            w.install(w.book.open("Custom"));
            CHECK(c->graph() == saved && w.snapshot().request(false).contains("source"));
            c->instances->setCurrentIndex(c->instances->findData("R1"));
            if (qEnvironmentVariableIsSet("M4_PROPERTIES_SNAPSHOT"))
                CHECK(w.grab().save(qEnvironmentVariable("M4_PROPERTIES_SNAPSHOT")));
            c->remove->click();
            CHECK(!c->graph()["properties"].toObject().contains("R1"));
            CHECK(!c->graph().contains("rotations"));
            c->undo->click();
            CHECK(c->graph() == saved);
            CHECK(w.save());
            w.change(true, true);
            for (int row = 0; row < c->palette->count(); ++row) {
                c->palette->setCurrentRow(row);
                const auto item = c->palette->currentItem();
                CHECK(!item->icon().isNull());
                QTest::keyClick(c->palette, Qt::Key_Return);
                QString id;
                for (const auto &key : c->graph()["parts"].toObject().keys())
                    if (key != "uno")
                        id = key;
                CHECK(!id.isEmpty() && c->graph()["parts"].toObject()[id].toString() == item->text());
                for (const auto &pin : b->catalog[id].toArray()) {
                    const auto name = id + "." + pin.toString();
                    CHECK(b->pinAt(b->pin(name)) == name);
                }
                if (item->text() == "Junction") {
                    CHECK(!c->rotate->isEnabled());
                } else {
                    const auto unturned = c->graph();
                    c->rotate->click();
                    CHECK(c->graph()["rotations"].toObject()[id] == 90);
                    for (const auto &pin : b->catalog[id].toArray()) {
                        const auto name = id + "." + pin.toString();
                        CHECK(b->pinAt(b->pin(name)) == name);
                    }
                    c->undo->click();
                    CHECK(c->graph() == unturned);
                }
                if (item->text() == "Capacitor" || item->text() == "Inductor") {
                    const bool capacitor = item->text() == "Capacitor";
                    auto hintEdit = static_cast<ValueEdit *>(c->value->lineEdit());
                    hintEdit->setText(capacitor ? "2200" : "1500000");
                    CHECK(hintEdit->suffixHint() == (capacitor ? " pF" : " nH"));
                    CHECK(hintEdit->conversionHint() == (capacitor ? "2.2 nF" : "1.5 mH"));
                    setValue(capacitor ? "2.2uF" : "1.5mH");
                    CHECK(c->graph()["properties"].toObject()[id].toObject()[capacitor ? "picofarads"
                                                                                       : "nanohenries"] ==
                          (capacitor ? 2200000 : 1500000));
                    c->undo->click();
                }
                c->undo->click();
                CHECK(c->graph()["parts"].toObject().size() == 1);
            }
            c->palette->setCurrentItem(c->palette->findItems("Potentiometer", Qt::MatchExactly).first());
            QTest::keyClick(c->palette, Qt::Key_Return);
            c->palette->setCurrentItem(c->palette->findItems("Buzzer", Qt::MatchExactly).first());
            QTest::keyClick(c->palette, Qt::Key_Return);
            if (qEnvironmentVariableIsSet("M4_CUSTOM_SNAPSHOT"))
                CHECK(w.grab().save(qEnvironmentVariable("M4_CUSTOM_SNAPSHOT")));
            click("RV1.W");
            click("uno.A0");
            click("uno.GND");
            click("BZ1.-");
            click("RV1.W");
            CHECK(c->message->text().contains("Wired to uno.A0"));
            click("uno.A0");
            CHECK(c->graph()["wires"].toArray().size() == 1);
            c->undo->click();
            auto plan = c->graph();
            CHECK(plan["wires"].toArray().size() == 2);
            c->remove->click();
            CHECK(c->graph()["wires"].toArray().size() == 1 && !b->catalog.contains("BZ1"));
            c->undo->click();
            CHECK(c->graph() == plan);
            w.run->click();
            CHECK(!w.control && w.status->text().contains("Design only"));
            dialog("Parts");
            CHECK(w.save());
            w.install(w.book.open("Parts"));
            CHECK(c->graph() == plan && !c->slider->isEnabled());
            w.change(true, true);
            CHECK(c->graph()["parts"].toObject().size() == 1);
            w.install(w.book.open("Parts"));
            CHECK(c->graph() == plan);
            w.change(true);
            CHECK(!c->isVisible() && w.headline->text() == "Ready to measure");
            CHECK(w.selection->count() == 0 && w.snapshot().circuit.isEmpty());
        }
        if (live) {
            run(w, true);
            CHECK(w.last["verdict"] == "pass" && w.last["response_cycles"].toArray().size() == 4);
            CHECK(b->light == true && b->pressed == true);
            if (qEnvironmentVariableIsSet("M4_SNAPSHOT"))
                CHECK(w.grab().save(qEnvironmentVariable("M4_SNAPSHOT")));
            c->slider->setValue(1500);
            CHECK(b->light == false && b->pressed == false);
            w.switchView->click();
            auto edit = w.editor();
            edit->setPlainText(edit->toPlainText().replace("pressed ? HIGH : LOW", "LOW"));
            CHECK(!c->slider->isEnabled());
            run(w, true);
            const int press = w.last["input_changes"].toArray()[1].toArray()[0].toInt();
            CHECK(press >= 8000000 && press <= 8000004);
            CHECK(w.last["verdict"] == "fail" && w.last["first_violation_cycle"].toInt() == press + 16000);
        }
    }
    static void live(const QString &root) {
        Window w(root);
        w.install(Sketch::blink("Blink"));
        w.show();
        QTest::qWait(50);
        w.openFile("timing.h");
        auto header = w.editor();
        const auto original = header->toPlainText();
        header->insertPlainText("#error M3 deliberate error\n");
        w.tabs->setCurrentIndex(0);
        run(w, false);
        CHECK(w.jump->isVisible());
        w.jump->click();
        CHECK(w.editor() == header && w.editor()->textCursor().blockNumber() == 0);
        header->undo();
        CHECK(header->toPlainText() == original);
        run(w, false);
        CHECK(w.logs->toPlainText().startsWith("Compiled"));
        run(w, true);
        CHECK(w.last["verdict"].toString() == "pass");
        w.monitor->start(false);
        QTest::qWait(100);
        CHECK(w.monitor->received == 13);
        header->setPlainText(QString(original).replace("250", "500"));
        run(w, true);
        CHECK(w.last["reason"].toString() == "period");
        run(w, true, true);
    }
};

int main(int argc, char **argv) {
    qputenv("QT_FORCE_STDERR_LOGGING", "1");
    QApplication::setAttribute(Qt::AA_DontUseNativeDialogs);
    QApplication app(argc, argv);
    app.setStyle("Fusion");
    QTemporaryDir tmp;
    CHECK(tmp.isValid());
    try {
#ifdef Q_OS_LINUX
        if (app.arguments().contains("--agent")) {
            CHECK(qEnvironmentVariableIsSet("M1A_HOME"));
            Workflow::projectAgent(tmp.path(), true);
            return 0;
        }
#endif
        if (app.arguments().contains("--multi")) {
            CHECK(qEnvironmentVariableIsSet("M1A_HOME"));
            Workflow::multi(tmp.filePath("Multi µ"), true);
        } else if (app.arguments().contains("--interactive")) {
            CHECK(qEnvironmentVariableIsSet("M1A_HOME"));
            Workflow::interactive(tmp.filePath("Live panel"), true);
        } else if (app.arguments().contains("--button")) {
            CHECK(qEnvironmentVariableIsSet("M1A_HOME"));
            Workflow::kit(tmp.filePath("Live kit"), true);
        } else if (app.arguments().contains("--live")) {
            CHECK(qEnvironmentVariableIsSet("M1A_HOME"));
            Workflow::live(tmp.filePath("Live µ"));
        } else {
            if (app.arguments().contains("--native")) {
                CHECK(app.platformName() == "wayland" || app.platformName() == "xcb");
            } else {
                CHECK(app.platformName() == "offscreen");
            }
#ifdef Q_OS_LINUX
            qunsetenv("M1A_HOME");
            Workflow::chat(tmp.path());
            Workflow::projectAgent(tmp.path(), false);
            if (app.arguments().contains("--codex-cli"))
                Workflow::codexCli();
            qputenv("XDG_DATA_HOME", QFile::encodeName(tmp.path()));
            configureUnoTools();
            CHECK(!qEnvironmentVariableIsSet("M1A_HOME"));
            const auto tools = tmp.filePath("SiFlux/Uno");
            CHECK(QDir().mkpath(tools));
            QFile ready(tools + "/ready");
            CHECK(ready.open(QIODevice::WriteOnly));
            ready.close();
            configureUnoTools();
            CHECK(qEnvironmentVariable("M1A_HOME") == tools);
            qputenv("M1A_HOME", "override");
            configureUnoTools();
            CHECK(qEnvironmentVariable("M1A_HOME") == "override");
            CHECK(ready.remove());
            qunsetenv("M1A_HOME");
#endif
            storage(tmp.filePath("Book µ"));
            Workflow::locations(tmp.filePath("Local"), tmp.filePath("Other µ"));
            Workflow::fileActions(tmp.filePath("Files µ"));
            Workflow::editor(tmp.filePath("Editor µ"));
            Workflow::layout(tmp.filePath("Layout µ"));
            Workflow::unnamedDraft(tmp.filePath("Unnamed µ"));
            Workflow::groups();
            Workflow::labels();
            Workflow::routing();
            Workflow::kit(tmp.filePath("Kit µ"), false);
            Workflow::interactive(tmp.filePath("Panel µ"), false);
            Workflow::multi(tmp.filePath("Multi µ"), false);
        }
    } catch (const QString &error) {
        qFatal("%s", qPrintable(error));
    }
    qInfo() << "Desktop checks passed" << app.platformName() << app.devicePixelRatio();
}
