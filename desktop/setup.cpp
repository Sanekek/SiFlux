#include "window.h"
#include <QDir>
#include <QEventLoop>
#include <QFileInfo>
#include <QMessageBox>
#include <QProcess>
#include <QProgressDialog>
#include <QStandardPaths>
#include <csignal>
#include <sys/prctl.h>
#include <unistd.h>

void Window::setupUno() {
    if (control)
        return;
    const auto destination =
        qEnvironmentVariableIsEmpty("M1A_HOME")
            ? QStandardPaths::writableLocation(QStandardPaths::GenericDataLocation) + "/SiFlux/Uno"
            : qEnvironmentVariable("M1A_HOME");
    consoleToggle->setChecked(true);
    output->setCurrentIndex(0);
    jump->hide();
    auto ready = [&] {
        if (!QFileInfo(destination + "/ready").isFile())
            return false;
        qputenv("M1A_HOME", QFile::encodeName(destination));
        status->setText("Uno tools installed");
        logs->setPlainText("Uno tools installed. Choose Build or Run to continue.\n" + destination);
        return true;
    };
    if (ready())
        return;
    logs->setPlainText("Build and simulation need Uno tools. Choose Tools → Set up Uno tools to install them."
                       "\nYou can keep editing, saving and wiring offline.");
    status->setText("Uno tools needed");
    QMessageBox prompt(QMessageBox::Question, "Set up Uno tools",
                       "Install AVR build tools and the Uno simulator?", QMessageBox::Cancel, this);
    prompt.setTextFormat(Qt::PlainText);
    prompt.setInformativeText(
        "Includes all AVR profiles. ESP32 needs a separate offline setup with tools/esp32_setup.py. SiFlux "
        "will reuse verified local files "
        "and download missing or mismatched "
        "files from Arduino and GitHub (about 78 MB at most). It will build simavr locally.\n\n"
        "No sketch is sent or built. No board is accessed.\n\nInstall location\n" +
        destination);
    auto install = prompt.addButton("Install tools", QMessageBox::AcceptRole);
    prompt.setDefaultButton(QMessageBox::Cancel);
    prompt.exec();
    if (prompt.clickedButton() != install)
        return;

    QProcess process;
    QProcessEnvironment env;
    env.insert("HOME", QDir::homePath());
    env.insert("PATH", "/usr/bin:/bin");
    env.insert("M1A_HOME", destination);
    for (auto key : {"SIMAVR_ARCHIVE", "ARDUINO_ARCHIVES", "ARDUINO_CLI"})
        if (qEnvironmentVariableIsSet(key))
            env.insert(key, qEnvironmentVariable(key));
    process.setProcessEnvironment(env);
    process.setWorkingDirectory(UNO_SETUP_DIR);
    process.setProcessChannelMode(QProcess::MergedChannels);
    process.setStandardInputFile(QProcess::nullDevice());
    process.setUnixProcessParameters(QProcess::UnixProcessFlag::CreateNewSession |
                                     QProcess::UnixProcessFlag::CloseFileDescriptors);
    process.setChildProcessModifier([parent = getpid(), &process] {
        if (prctl(PR_SET_PDEATHSIG, SIGTERM) || getppid() != parent)
            process.failChildProcessModifier("Cannot supervise setup");
    });
    QProgressDialog progress("Preparing Uno tools…", "Cancel", 0, 0, this);
    progress.setWindowTitle("Set up Uno tools");
    progress.setMinimumWidth(440);
    progress.setMinimumDuration(0);
    QByteArray tail;
    bool truncated = false;
    auto drain = [&] {
        tail += process.readAll();
        if (tail.size() > 8192) {
            truncated = true;
            tail = tail.right(8192);
        }
        progress.setLabelText(QString::fromUtf8(tail).trimmed().section('\n', -1).left(120));
    };
    connect(&process, &QProcess::readyRead, &progress, drain);
    connect(&process, &QProcess::finished, &progress, &QDialog::accept);
    connect(&process, &QProcess::errorOccurred, &progress, [&](QProcess::ProcessError error) {
        if (error == QProcess::FailedToStart)
            progress.reject();
    });
    status->setText("Installing Uno tools…");
    process.start("/usr/bin/python3", {"-I", "-B", "provision.py", "--desktop-install"});
    if (process.state() != QProcess::NotRunning)
        progress.exec();
    const bool cancelled = process.state() != QProcess::NotRunning;
    if (cancelled) {
        QEventLoop stopping;
        connect(&process, &QProcess::finished, &stopping, &QEventLoop::quit);
        QTimer::singleShot(1500, &stopping, [&] {
            if (process.processId() > 1)
                kill(-process.processId(), SIGKILL);
            process.kill();
        });
        process.terminate();
        if (process.state() != QProcess::NotRunning)
            stopping.exec(QEventLoop::ExcludeUserInputEvents);
    }
    drain();
    if (ready())
        return;
    const auto reason =
        cancelled ? QString("Setup cancelled.")
        : process.error() == QProcess::FailedToStart
            ? QString("Cannot start setup. Check /usr/bin/python3 and the SiFlux build directory.")
            : QString::fromUtf8(tail).trimmed();
    status->setText(cancelled ? "Setup cancelled" : "Uno setup failed");
    logs->setPlainText((truncated ? QString("Earlier setup output omitted.\n") : QString()) + reason +
                       "\nChoose Tools → Set up Uno tools to try again.");
}
