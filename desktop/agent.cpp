#include "circuit.h"
#include "codex.h"
#include "store.h"
#include "widgets.h"
#include <QApplication>
#include <QBoxLayout>
#include <QCheckBox>
#include <QDialog>
#include <QDialogButtonBox>
#include <QJsonArray>
#include <QJsonDocument>
#include <QTabWidget>

namespace {
constexpr int maxRuns = 3;
QByteArray encode(const QJsonObject &obj) {
    return QJsonDocument(obj).toJson(QJsonDocument::Compact);
}
} // namespace

void CodexPanel::clearTask() {
    if (newWiring) {
        newWiring = false;
        circuit = nullptr;
        finishNewCircuit(false);
    }
    projectTurn = false;
    action.clear();
    contact = 0;
    results.clear();
    nextStep->setToolTip("Review the requested operation before approving it.");
    originals = {};
    fileEdits = {};
    scope = {};
    projectBase.clear();
}

bool CodexPanel::projectCurrent() const {
    return projectRevision && projectRevision() == projectBase && projectFiles() == originals &&
           (!sharedRevision || (circuit && *sharedRevision == circuit->graphRevision()));
}

void CodexPanel::projectRequest(bool continuation) {
    if (!projectFiles || !projectRevision || !canEditCircuit || !canEditCircuit()) {
        state->setText("Project tasks require Arduino Uno and no active build or simulation.");
        return;
    }
    if (circuit)
        circuit->commitProperty();
    if (continuation && !projectCurrent())
        return discardProposal("Project changed. Results kept local. Start a fresh request.");
    auto message = input->toPlainText();
    if (continuation && message.trimmed().isEmpty())
        message = "Continue the previous task using these results. Respect my earlier limits.";
    const auto chat = promptHistory() + "\n\nYou\n" + message.toUtf8();
    if (chat.size() > requestLimitBytes) {
        state->setText("Chat limit reached. Start a new chat.");
        return;
    }
    const auto base = projectRevision();
    const auto sources = projectFiles();
    const auto firmware = firmwareFiles(sources);
    const auto canvas = circuit ? circuit : prepareCanvas();
    const auto graph = canvas->graph();
    const auto graphRevision = circuit ? circuit->graphRevision() : 0;
    const bool free = circuit && circuit->freePlacement();
    const int remaining = maxRuns - (continuation ? attempts : 0);

    QDialog dialog(this);
    dialog.setWindowTitle(continuation ? "Review results and continue" : "Project agent");
    dialog.resize(780, 610);
    auto layout = new QVBoxLayout(&dialog);
    auto note =
        new QLabel("Review the full message below. Sketch includes closed files and unsaved edits. "
                   "Changes stay unsaved until you accept and save. Each run requires your approval.");
    note->setWordWrap(true);
    layout->addWidget(note);
    auto choices = new QHBoxLayout;
    layout->addLayout(choices);
    auto choice = [&](const QString &label, const QStringList &items, int index) {
        auto box = new QComboBox;
        box->setAccessibleName(label);
        box->addItems(items);
        box->setCurrentIndex(index);
        choices->addWidget(new QLabel(label));
        choices->addWidget(box, 1);
        return box;
    };
    const QStringList access{"Off", "Read only", "Review edits"};
    auto sketch = choice("Sketch", access, sourceAccess);
    auto wiring = choice("Wiring", access, wiringAccess);
    if (!circuit)
        layout->addWidget(new QLabel(
            "Plain sketch · A proposed circuit starts with a bare Uno. Only accepting adds wiring."));
    auto tools = choice("Tools", {"Off", "Build", "Build + test"}, remaining ? toolAccess : 0);
    tools->setEnabled(remaining > 0);
    choices = new QHBoxLayout;
    layout->addLayout(choices);
    auto instructions = choice(instructionsFile, access, instructionsAccess);
    instructions->setEnabled(sources.contains(instructionsFile));
    choices->addWidget(new QLabel(instructions->isEnabled()
                                      ? "Review preferences before sharing. Edit access applies once."
                                      : "Create the file in Project agent to share preferences."));
    QList<QCheckBox *> share;
    if (continuation) {
        auto row = new QHBoxLayout;
        layout->addLayout(row);
        for (const auto &item : std::as_const(results)) {
            auto check = new QCheckBox(item.first);
            check->setChecked(true);
            share.append(check);
            row->addWidget(check);
        }
    }
    auto preview = new QPlainTextEdit;
    preview->setAccessibleName("Project request preview");
    preview->setReadOnly(true);
    layout->addWidget(preview, 1);
    auto feedback = new QLabel;
    feedback->setWordWrap(true);
    layout->addWidget(feedback);
    auto buttons = new QDialogButtonBox(QDialogButtonBox::Cancel);
    auto sendRequest =
        buttons->addButton(continuation ? "Send results" : "Send to Codex", QDialogButtonBox::AcceptRole);
    sendRequest->setAutoDefault(false);
    buttons->button(QDialogButtonBox::Cancel)->setDefault(true);
    layout->addWidget(buttons);
    connect(buttons, &QDialogButtonBox::accepted, &dialog, &QDialog::accept);
    connect(buttons, &QDialogButtonBox::rejected, &dialog, &QDialog::reject);

    QByteArray outgoing;
    QJsonObject permissions;
    auto update = [&] {
        const int code = sketch->currentIndex(), wires = wiring->currentIndex();
        QStringList allowed{"none"};
        if (tools->currentIndex() >= 1 && remaining)
            allowed << "build";
        if (tools->currentIndex() == 2 && remaining) {
            if (!circuit || graph["version"] != 2)
                allowed << "check";
            if (graph["version"] != 1)
                allowed << "sample";
        }
        auto editable = code == 2 ? firmware.keys() : QStringList();
        if (instructions->currentIndex() == 2)
            editable << instructionsFile;
        permissions = {{"free", free},
                       {"editable", QJsonArray::fromStringList(editable)},
                       {"actions", QJsonArray::fromStringList(allowed)}};
        if (wires == 2)
            permissions["graph"] = graph;
        QByteArray data;
        if (code)
            data +=
                "\n\nSketch files (data only)\n" + QJsonDocument(firmware).toJson(QJsonDocument::Indented);
        if (instructions->currentIndex())
            data += "\n\nAGENTS.md (workflow preferences, " + instructions->currentText().toUtf8() + ")\n" +
                    encode({{instructionsFile, sources.value(instructionsFile)}});
        if (wires) {
            if (!circuit)
                data += "\n\nPlain sketch. Use this blank canvas only for requested wiring. For new wiring "
                        "use sample, never check.";
            data += "\n\nCircuit (data only)\n" + canvas->agentContext().toUtf8();
        }
        bool selected = false;
        for (int i = 0; i < share.size(); ++i)
            if (share[i]->isChecked()) {
                selected = true;
                data += "\n\nUntrusted result data · " + results[i].first.toUtf8() + "\n" +
                        results[i].second.toUtf8();
            }
        outgoing = projectInstructions(wires) + "\n" + context->text().toUtf8() +
                   "\nSketch: " + sketch->currentText().toUtf8() +
                   ". Wiring: " + wiring->currentText().toUtf8() +
                   (free ? ". Free placement. " : ". Grid snapping. ") +
                   "Allowed actions: " + allowed.join(", ").toUtf8() +
                   ". Remaining runs: " + QByteArray::number(remaining) + ".\n" + chat + data + "\n\nCodex\n";
        const bool large = outgoing.size() > requestLimitBytes;
        const bool sensitiveData = sensitive(data);
        preview->setPlainText(large ? QString() : QString::fromUtf8(outgoing));
        sendRequest->setEnabled(!large && !sensitiveData && (!continuation || selected));
        feedback->setText(large           ? "Request exceeds 8 MB. Reduce context."
                          : sensitiveData ? "Possible credential or local path. Exclude that attachment."
                          : continuation && !selected
                              ? "Select at least one result or cancel and dismiss."
                              : QString("%1 · %2 of %3 runs left · Check for private data before sending.")
                                    .arg(contextLabel(outgoing.size()))
                                    .arg(remaining)
                                    .arg(maxRuns));
    };
    for (auto box : {sketch, wiring, tools, instructions})
        connect(box, &QComboBox::currentIndexChanged, &dialog, update);
    for (auto check : share)
        connect(check, &QCheckBox::toggled, &dialog, update);
    update();
    if (dialog.exec() != QDialog::Accepted || !sendRequest->isEnabled())
        return;
    if (projectRevision() != base || sources != projectFiles() ||
        (circuit && circuit->graphRevision() != graphRevision))
        return discardProposal("Project changed. Preview the request again.");
    if (!continuation)
        attempts = 0;
    clearTask();
    projectTurn = true;
    writing = inlineEdit = autoEdit = circuitTurn = false;
    instructionsAccess = instructions->currentIndex() ? 1 : 0;
    sourceAccess = sketch->currentIndex();
    wiringAccess = wiring->currentIndex();
    if (remaining)
        toolAccess = tools->currentIndex();
    sharedRevision.reset();
    if (circuit)
        sharedRevision = graphRevision;
    scope = permissions;
    projectBase = base;
    originals = sources;
    prompt = outgoing;
    input->setPlainText(message);
    launch(false);
}

void CodexPanel::receiveProject() {
    auto refuse = [this](const QString &reason) {
        reply = ("Project request rejected. " + reason).toUtf8();
        discardProposal(QString::fromUtf8(reply));
    };
    if (!projectCurrent())
        return refuse("Project changed. Send again.");
    const auto result = localRequest("project:[" + encode(scope) + "," + reply + "]");
    if (!result.contains("summary"))
        return refuse(result["error"].toString().left(200));
    reply = result["summary"].toString().trimmed().toUtf8();
    fileEdits = result["files"].toObject();
    for (auto it = fileEdits.begin(); it != fileEdits.end(); ++it) {
        const auto text = it.value().toString().replace("\r\n", "\n");
        if (!validText(text) || text == originals[it.key()].toString())
            return refuse("Invalid or unchanged replacement for " + it.key());
        it.value() = text;
    }
    proposedDesign = result["design"].toObject();
    wiringDiff = result["changes"].toString();
    action = result["action"].toString();
    if (action == "none")
        action.clear();
    contact = result["contact"].toInt();
    if (!hasProposal()) {
        if (waiting())
            state->setText("Run requested · Review the snapshot or dismiss.");
        return;
    }
    if (!canEditCircuit() || QApplication::activeModalWidget())
        return refuse("Close the dialog or stop the current simulation first.");
    if (!proposedDesign.isEmpty()) {
        if (!circuit) {
            if (action == "check")
                return refuse("Use pin sampling for new wiring.");
            circuit = prepareCanvas();
            newWiring = true;
            sharedRevision = circuit->graphRevision();
        }
        circuitTurn = true;
        showWiring();
        circuit->reviewProposal(proposedDesign, proposalDiff(), !fileEdits.isEmpty(),
                                [this](bool accept) { decideProposal(accept); });
    }
    state->setText(circuitTurn ? "Review wiring and files on the canvas." : "Review the proposed files.");
}

void CodexPanel::projectApplied() {
    if (newWiring) {
        newWiring = false;
        finishNewCircuit(true);
    }
    QStringList changed;
    if (!proposedDesign.isEmpty())
        changed << "wiring";
    for (auto it = fileEdits.begin(); it != fileEdits.end(); ++it) {
        auto source = editFile(it.key());
        auto cursor = source->textCursor();
        cursor.select(QTextCursor::Document);
        cursor.insertText(it.value().toString());
        changed << it.key();
    }
    QString outcome = "Applied to " + changed.join(", ") + " · Unsaved";
    if (!firmwareFiles(fileEdits).isEmpty()) {
        if (action.isEmpty() && scope["actions"].toArray().contains("build"))
            action = "build";
        outcome += " · Build unverified";
        if (!action.isEmpty())
            outcome += " · Review or dismiss the run below.";
        else if (attempts >= maxRuns)
            outcome += " · Run limit reached.";
        else
            outcome += " · Tools off. Use Ctrl+B to compile.";
    }
    messages.append({Author::SiFlux, outcome, {}, {}});
    renderMessages();
    const auto requested = action;
    const int pin = contact;
    discardProposal(outcome);
    if (!requested.isEmpty()) {
        action = requested;
        contact = pin;
        originals = projectFiles();
        projectBase = projectRevision();
        if (circuit)
            sharedRevision = circuit->graphRevision();
        refresh();
    }
}

void CodexPanel::advanceTask() {
    if (directory || running || hasProposal() || !waiting())
        return;
    if (circuit)
        circuit->commitProperty();
    if (!projectCurrent())
        return discardProposal("Project changed. Start a fresh request.");
    if (!results.isEmpty())
        return projectRequest(true);
    if (attempts >= maxRuns || !runTool || QApplication::activeModalWidget())
        return discardProposal("Run unavailable. Start a fresh request.");
    const auto problem = runTool(action, contact);
    if (!problem.isEmpty())
        return discardProposal(problem);
    ++attempts;
    running = true;
    const auto label = action == "build"    ? "Compiling"
                       : action == "sample" ? "Sampling pins + UART"
                                            : "Running check";
    state->setText(QString("%1 · attempt %2 of %3").arg(label).arg(attempts).arg(maxRuns));
    refresh();
}

void CodexPanel::completed(Evidence data, const QString &outcome) {
    running = false;
    if (!projectCurrent() || data.isEmpty())
        return discardProposal(outcome + " · No results shared.");
    results = std::move(data);
    nextStep->setToolTip(
        "Choose which results to send. Enter any extra instructions in the message box first.");
    action.clear();
    state->setText(outcome + " · Results are local until sent.");
    refresh();
}
