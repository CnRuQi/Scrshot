#include "app_settings.h"

#include <QCoreApplication>
#include <QDir>
#include <QFile>
#include <QFileInfo>
#include <QSettings>
#include <QStandardPaths>

#ifdef Q_OS_WIN
#include <windows.h>
#endif

namespace {

// 目录可写性探测（避免直接假定程序目录可写）
bool dirWritable(const QString& dir)
{
    if (dir.isEmpty()) return false;
    QFile probe(QDir(dir).filePath(QStringLiteral(".scrshot_write_probe")));
    if (!probe.open(QIODevice::WriteOnly)) return false;
    probe.write("ok");
    probe.close();
    probe.remove();
    return true;
}

} // namespace

QString portableDataRoot()
{
    static const QString root = []() -> QString {
        QString appDir;
#ifdef Q_OS_WIN
        wchar_t buf[MAX_PATH] = {0};
        if (GetModuleFileNameW(nullptr, buf, MAX_PATH) > 0) {
            appDir = QFileInfo(QString::fromWCharArray(buf)).absolutePath();
        }
#endif
        if (appDir.isEmpty()) {
            appDir = QCoreApplication::applicationDirPath();
        }
        if (dirWritable(appDir)) return appDir;

        // 回退：程序目录不可写（如放在 Program Files）
        const QString fallback = QStandardPaths::writableLocation(QStandardPaths::AppDataLocation);
        if (!fallback.isEmpty()) {
            QDir().mkpath(fallback);
            if (dirWritable(fallback)) return fallback;
        }
        return appDir;
    }();
    return root;
}

QString portableConfigPath()
{
    const QString dir = QDir(portableDataRoot()).filePath(QStringLiteral("config"));
    QDir().mkpath(dir);
    return QDir(dir).filePath(QStringLiteral("scrshot.ini"));
}

QString portableLogPath()
{
    const QString dir = QDir(portableDataRoot()).filePath(QStringLiteral("logs"));
    QDir().mkpath(dir);
    return QDir(dir).filePath(QStringLiteral("scrshot.log"));
}

QSettings& appSettings()
{
    static QSettings* settings = new QSettings(portableConfigPath(), QSettings::IniFormat);
    return *settings;
}
