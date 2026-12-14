#include "window.h"
#include <QApplication>
#include <QMessageBox>
#include <QStandardPaths>

int main(int argc, char **argv) {
    configureUnoTools();
    QApplication app(argc, argv);
    app.setApplicationName("SiFlux");
    app.setStyle("Fusion");
    try {
        const auto root = qEnvironmentVariable(
            "SIFLUX_HOME",
            QStandardPaths::writableLocation(QStandardPaths::AppLocalDataLocation) + "/Sketches");
        Window window(root);
        window.offerRecovery();
        window.show();
        return app.exec();
    } catch (const QString &error) {
        QMessageBox::critical(nullptr, "Sketchbook unavailable", error);
        return 1;
    }
}
