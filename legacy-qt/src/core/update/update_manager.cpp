#include "update_manager.h"
#include "../app_settings.h"
#include "../network/network_proxy_manager.h"
#include <QSettings>
#include <QCoreApplication>
#include <QDir>
#include <QFileInfo>
#include <QJsonDocument>
#include <QJsonObject>
#include <QJsonArray>
#include <QVersionNumber>
#include <QProcess>
#include <QTimer>
#include <QDateTime>

#ifdef Q_OS_WIN
#include <windows.h>
#include <shellapi.h>
#endif
#include <QDebug>

static const char* GITHUB_API_OFFICIAL = "https://api.github.com/repos/CnRuQi/Scrshot/releases/latest";
static const char* GITHUB_API_MIRROR   = "https://api.github.com/repos/CnRuQi/Scrshot/releases/latest";

UpdateManager& UpdateManager::instance()
{
    static UpdateManager s_mgr;
    return s_mgr;
}

UpdateManager::UpdateManager(QObject* parent)
    : QObject(parent)
{
    m_nam = std::make_unique<QNetworkAccessManager>(this);

    // 监听全局网络代理变动，即时清理缓存连接池
    connect(&NetworkProxyManager::instance(), &NetworkProxyManager::proxyConfigChanged, this, [this]() {
        if (m_nam) {
            m_nam->clearConnectionCache();
            qDebug() << "[UpdateManager] 已响应代理配置变动，刷新连接池缓存";
        }
    });

    QSettings& settings = appSettings();
    m_autoCheckOnStartup = settings.value("Update/AutoCheckOnStartup", true).toBool();
}

void UpdateManager::setAutoCheckOnStartup(bool enable)
{
    if (m_autoCheckOnStartup != enable) {
        m_autoCheckOnStartup = enable;
        QSettings& settings = appSettings();
        settings.setValue("Update/AutoCheckOnStartup", enable);
    }
}

void UpdateManager::checkForUpdates(bool silent)
{
    cancelCheck();
    emit checkStarted(silent);
    requestReleaseApi(QString::fromLatin1(GITHUB_API_OFFICIAL), silent);
}

void UpdateManager::cancelCheck()
{
    if (!m_checkReply) return;
    QNetworkReply* reply = m_checkReply;
    m_checkReply = nullptr;
    reply->disconnect(this);
    reply->abort();
    reply->deleteLater();
}

void UpdateManager::requestReleaseApi(const QString& url, bool silent)
{
    QNetworkRequest request;
    request.setUrl(QUrl(url));
    request.setAttribute(QNetworkRequest::RedirectPolicyAttribute, QNetworkRequest::NoLessSafeRedirectPolicy);
    request.setHeader(QNetworkRequest::UserAgentHeader,
        QString("Scrshot-App/%1 (Windows x64)").arg(QCoreApplication::applicationVersion()));
    request.setRawHeader("Accept", "application/vnd.github.v3+json");

    QNetworkReply* reply = m_nam->get(request);
    m_checkReply = reply;

    // 12 秒超时看门狗
    auto* timeoutTimer = new QTimer(reply);
    timeoutTimer->setSingleShot(true);
    connect(timeoutTimer, &QTimer::timeout, this, [this, reply]() {
        if (m_checkReply == reply && reply->isRunning()) {
            qWarning() << "[Update] 检查更新请求超时";
            reply->abort();
        }
    });
    timeoutTimer->start(12000);

    connect(reply, &QNetworkReply::finished, this, [this, reply, silent, timeoutTimer]() {
        timeoutTimer->stop();
        if (m_checkReply != reply) return; // 过期应答
        m_checkReply = nullptr;
        reply->deleteLater();

        const int statusCode = reply->attribute(QNetworkRequest::HttpStatusCodeAttribute).toInt();
        if (reply->error() != QNetworkReply::NoError || (statusCode >= 400 && statusCode < 600)) {
            QString errStr = reply->errorString();
            if (reply->error() == QNetworkReply::OperationCanceledError) {
                errStr = "检查更新超时，请检查网络或在设置中配置自定义代理";
            } else if (statusCode == 404) {
                errStr = "未发现远端发布版本 (HTTP 404)";
            } else if (statusCode == 403) {
                errStr = "请求频率过高受限 (HTTP 403: API rate limit exceeded)";
            }
            emit checkFailed(QString("检查更新失败: %1").arg(errStr), silent);
            return;
        }
        parseReleaseJson(reply->readAll(), silent);
    });
}

void UpdateManager::parseReleaseJson(const QByteArray& jsonData, bool silent)
{
    QJsonParseError parseErr;
    QJsonDocument doc = QJsonDocument::fromJson(jsonData, &parseErr);
    if (parseErr.error != QJsonParseError::NoError || !doc.isObject()) {
        emit checkFailed("解析远端版本信息失败 (JSON 格式错误)", silent);
        return;
    }

    QJsonObject obj = doc.object();
    QString tagName = obj.value("tag_name").toString().trimmed();
    if (tagName.isEmpty()) {
        emit checkFailed("远端版本信息不完整 (缺少 tag_name)", silent);
        return;
    }

    QString remoteVerStr = tagName;
    if (remoteVerStr.startsWith('v', Qt::CaseInsensitive)) {
        remoteVerStr = remoteVerStr.mid(1);
    }

    QString currentVerStr = QCoreApplication::applicationVersion().trimmed();
    if (currentVerStr.startsWith('v', Qt::CaseInsensitive)) {
        currentVerStr = currentVerStr.mid(1);
    }

    QVersionNumber currentVer = QVersionNumber::fromString(currentVerStr);
    QVersionNumber remoteVer  = QVersionNumber::fromString(remoteVerStr);

    bool hasNewer = (remoteVer > currentVer);

    UpdateInfo info;
    info.version = remoteVerStr;
    info.tagName = tagName;
    info.title = obj.value("name").toString().trimmed();
    if (info.title.isEmpty()) info.title = QString("Scrshot %1").arg(tagName);
    info.releaseNotes = obj.value("body").toString();
    info.publishedAt = obj.value("published_at").toString();
    info.hasUpdate = hasNewer;

    // 寻找 windows-x64 zip 资产
    QJsonArray assets = obj.value("assets").toArray();
    for (const auto& aVal : assets) {
        QJsonObject aObj = aVal.toObject();
        QString name = aObj.value("name").toString();
        if (name.contains("scrshot-", Qt::CaseInsensitive) && name.endsWith("-windows-x64.zip", Qt::CaseInsensitive)) {
            info.assetName = name;
            info.sizeBytes = aObj.value("size").toInteger();
            info.downloadUrl = aObj.value("browser_download_url").toString();
            break;
        }
    }

    // 若未精准匹配，兜底查找任意 .zip 资产
    if (info.downloadUrl.isEmpty()) {
        for (const auto& aVal : assets) {
            QJsonObject aObj = aVal.toObject();
            QString name = aObj.value("name").toString();
            if (name.endsWith(".zip", Qt::CaseInsensitive) && !name.contains("plugin", Qt::CaseInsensitive)) {
                info.assetName = name;
                info.sizeBytes = aObj.value("size").toInteger();
                info.downloadUrl = aObj.value("browser_download_url").toString();
                break;
            }
        }
    }

    qDebug() << "[Update] 版本检查: 当前" << currentVerStr << "远端" << remoteVerStr
             << (hasNewer ? "有更新" : "已是最新") << "asset:" << info.assetName;
    if (!hasNewer) {
        emit noUpdateAvailable(silent);
    } else if (info.downloadUrl.isEmpty()) {
        emit checkFailed(QString("发现新版本 v%1 但未找到可用的 Windows 更新包").arg(remoteVerStr), silent);
    } else {
        emit updateAvailable(info, silent);
    }
}

void UpdateManager::startDownload(const UpdateInfo& info)
{
    cancelDownload();

    if (info.downloadUrl.isEmpty()) {
        emit downloadFailed("未找到有效的更新包下载地址");
        return;
    }

    // 下载源：GitHub Releases（CnRuQi/Scrshot），直连不经过第三方镜像
    QString finalDownloadUrl = info.downloadUrl.trimmed();

    m_currentDownloadingZip = QDir::tempPath() + QString("/scrshot_update_%1.zip").arg(info.version);
    if (QFile::exists(m_currentDownloadingZip)) {
        QFile::remove(m_currentDownloadingZip);
    }

    m_downloadFile = new QFile(m_currentDownloadingZip, this);
    if (!m_downloadFile->open(QIODevice::WriteOnly)) {
        emit downloadFailed("无法在临时目录创建更新文件");
        delete m_downloadFile;
        m_downloadFile = nullptr;
        return;
    }

    QNetworkRequest request;
    request.setUrl(QUrl(finalDownloadUrl));
    request.setAttribute(QNetworkRequest::RedirectPolicyAttribute, QNetworkRequest::NoLessSafeRedirectPolicy);
    request.setHeader(QNetworkRequest::UserAgentHeader,
        QString("Scrshot-App/%1 (Windows x64)").arg(QCoreApplication::applicationVersion()));

    m_downloadReply = m_nam->get(request);
    m_speedTimer.start();
    m_lastBytes = 0;
    m_currentSpeedMBs = 0.0;

    // 15 秒连接看门狗：防止代理服务器挂起或被阻断导致界面一直卡在 0%
    auto* connWatchdog = new QTimer(m_downloadReply);
    connWatchdog->setSingleShot(true);
    connect(connWatchdog, &QTimer::timeout, this, [this]() {
        if (m_downloadReply && m_downloadReply->isRunning() && m_lastBytes == 0) {
            qWarning() << "[Update] 下载连接 15 秒无响应，主动中断";
            m_downloadReply->abort();
        }
    });
    connWatchdog->start(15000);
    connect(m_downloadReply, &QNetworkReply::readyRead, connWatchdog, &QTimer::stop);

    connect(m_downloadReply, &QNetworkReply::readyRead, this, [this]() {
        if (m_downloadFile && m_downloadFile->isOpen() && m_downloadReply) {
            m_downloadFile->write(m_downloadReply->readAll());
        }
    });

    connect(m_downloadReply, &QNetworkReply::downloadProgress, this, [this](qint64 bytesReceived, qint64 bytesTotal) {
        qint64 elapsedMs = m_speedTimer.elapsed();
        if (elapsedMs >= 500) {
            qint64 delta = bytesReceived - m_lastBytes;
            m_currentSpeedMBs = (delta / (1024.0 * 1024.0)) / (elapsedMs / 1000.0);
            m_speedTimer.restart();
            m_lastBytes = bytesReceived;
        }
        emit downloadProgress(bytesReceived, bytesTotal, m_currentSpeedMBs);
    });

    connect(m_downloadReply, &QNetworkReply::finished, this, [this]() {
        if (!m_downloadReply) return;
        QNetworkReply* reply = m_downloadReply;
        m_downloadReply = nullptr;
        reply->deleteLater();

        if (m_downloadFile) {
            m_downloadFile->flush();
            m_downloadFile->close();
            delete m_downloadFile;
            m_downloadFile = nullptr;
        }

        int statusCode = reply->attribute(QNetworkRequest::HttpStatusCodeAttribute).toInt();
        if (reply->error() != QNetworkReply::NoError || (statusCode >= 400 && statusCode < 600)) {
            QFile::remove(m_currentDownloadingZip);
            QString errStr;
            if (reply->error() == QNetworkReply::OperationCanceledError) {
                errStr = "下载连接超时 (15秒无响应)，请检查代理端口或网络连接";
            } else if (reply->error() == QNetworkReply::ConnectionRefusedError) {
                errStr = "代理服务器连接被拒绝，请确认本地代理软件 (如 127.0.0.1:7890) 已启动并监听对应端口";
            } else {
                errStr = QString("HTTP %1 - %2").arg(statusCode).arg(reply->errorString());
            }
            emit downloadFailed("下载更新失败: " + errStr);
            return;
        }

        emit downloadFinished(m_currentDownloadingZip);
    });
}

void UpdateManager::cancelDownload()
{
    if (m_downloadReply) {
        m_downloadReply->abort();
        m_downloadReply->deleteLater();
        m_downloadReply = nullptr;
    }
    if (m_downloadFile) {
        m_downloadFile->close();
        delete m_downloadFile;
        m_downloadFile = nullptr;
    }
    if (!m_currentDownloadingZip.isEmpty() && QFile::exists(m_currentDownloadingZip)) {
        QFile::remove(m_currentDownloadingZip);
    }
}

bool UpdateManager::checkInstallDirWritePermission(QString* errorMsg) const
{
    QString appDir = QCoreApplication::applicationDirPath();
    QString testFilePath = appDir + "/.scrshot_write_test.tmp";

    QFile testFile(testFilePath);
    if (!testFile.open(QIODevice::WriteOnly)) {
        if (errorMsg) {
            *errorMsg = QString("程序安装目录无写入权限:\n%1\n\n可能是安装在系统保护目录（如 Program Files），需要管理员权限。").arg(appDir);
        }
        return false;
    }
    testFile.close();
    testFile.remove();
    return true;
}

bool UpdateManager::executeUpdaterAndRestart(const QString& zipFilePath, QString* errorMsg, bool forceElevate)
{
    QString appDir = QCoreApplication::applicationDirPath();
    qint64 currentPid = QCoreApplication::applicationPid();

    // 目录不可写（如 Program Files）或明确要求提权时，走 UAC 管理员授权执行更新脚本
    bool needElevate = forceElevate || !checkInstallDirWritePermission(nullptr);

    QString stamp = QString::number(QDateTime::currentMSecsSinceEpoch());
    QString extractDir = QDir::tempPath() + "/scrshot_update_unpack_" + stamp;
    QString batPath = QDir::tempPath() + "/scrshot_updater_" + stamp + ".bat";
    QFile batFile(batPath);
    if (!batFile.open(QIODevice::WriteOnly | QIODevice::Truncate)) {
        if (errorMsg) *errorMsg = "无法创建升级辅助脚本: " + batPath;
        return false;
    }

    QString batContent = QString(
        "@echo off\r\n"
        "chcp 65001 >nul\r\n"
        "title Scrshot Auto Updater\r\n"
        "\r\n"
        "set OLD_PID=%~1\r\n"
        "set ZIP_FILE=%~2\r\n"
        "set TARGET_DIR=%~3\r\n"
        "set EXTRACT_DIR=%~4\r\n"
        "\r\n"
        "echo ======================================================\r\n"
        "echo   Scrshot 正在自动升级部署，请稍候...\r\n"
        "echo ======================================================\r\n"
        "\r\n"
        ":: 1. 等待主程序旧进程完全释放退出\r\n"
        "echo [*] 等待原程序退出 (PID: %OLD_PID%)...\r\n"
        ":wait_pid\r\n"
        "timeout /t 1 /nobreak >nul\r\n"
        "tasklist /fi \"PID eq %OLD_PID%\" 2>nul | findstr /i \"%OLD_PID%\" >nul\r\n"
        "if %ERRORLEVEL% equ 0 (\r\n"
        "    goto wait_pid\r\n"
        ")\r\n"
        "timeout /t 1 /nobreak >nul\r\n"
        "\r\n"
        ":: 2. 解压新版本更新包到独立临时目录\r\n"
        "echo [*] 解压新版本更新包...\r\n"
        "if exist \"%EXTRACT_DIR%\" rmdir /s /q \"%EXTRACT_DIR%\"\r\n"
        "mkdir \"%EXTRACT_DIR%\"\r\n"
        "tar.exe -xf \"%ZIP_FILE%\" -C \"%EXTRACT_DIR%\"\r\n"
        "if %ERRORLEVEL% neq 0 (\r\n"
        "    powershell.exe -NoProfile -NonInteractive -Command \"Expand-Archive -Path \\'%ZIP_FILE%\\' -DestinationPath \\'%EXTRACT_DIR%\\' -Force\"\r\n"
        ")\r\n"
        "\r\n"
        ":: 3. 更新包根目录直接包含 scrshot.exe\r\n"
        "set SOURCE_DIR=%EXTRACT_DIR%\r\n"
        "if not exist \"%SOURCE_DIR%\\scrshot.exe\" (\r\n"
        "    echo [!] 错误: 未能在更新包中找到 scrshot.exe 可执行文件\r\n"
        "    pause\r\n"
        "    exit /b 1\r\n"
        ")\r\n"
        "\r\n"
        ":: 4. 使用 robocopy 覆盖程序目录，严格排除 plugins / config / logs\r\n"
        "echo [*] 覆盖程序核心文件 (已保护 plugins/config/logs)...\r\n"
        "robocopy \"%SOURCE_DIR%\" \"%TARGET_DIR%\" /E /XD \"plugins\" \"config\" \"logs\" /XF \"*.ini\" \"*.log\" /R:3 /W:1 >nul\r\n"
        "\r\n"
        ":: 5. 通过系统 Shell 以普通权限重新启动新版 Scrshot\r\n"
        "echo [*] 正在拉起新版本 Scrshot...\r\n"
        "start \"\" explorer.exe \"%TARGET_DIR%\\scrshot.exe\"\r\n"
        "\r\n"
        ":: 6. 清理临时解压包与自删批处理脚本\r\n"
        "echo [*] 清理临时升级缓存...\r\n"
        "rmdir /s /q \"%EXTRACT_DIR%\" 2>nul\r\n"
        "del \"%ZIP_FILE%\" 2>nul\r\n"
        "(goto) 2>nul & del \"%~f0\"\r\n"
    );

    batFile.write(batContent.toUtf8());
    batFile.close();

    QStringList args;
    args << "/c" << QDir::toNativeSeparators(batPath)
         << QString::number(currentPid)
         << QDir::toNativeSeparators(zipFilePath)
         << QDir::toNativeSeparators(appDir)
         << QDir::toNativeSeparators(extractDir);

#ifdef Q_OS_WIN
    if (needElevate) {
        // 用 ShellExecuteExW(runas) 请求 UAC 提权执行批处理
        QString nativeBat = QDir::toNativeSeparators(batPath);
        QString params = QStringLiteral("/c \"\"%1\" %2 \"%3\" \"%4\" \"%5\"\"")
            .arg(nativeBat)
            .arg(QString::number(currentPid))
            .arg(QDir::toNativeSeparators(zipFilePath), QDir::toNativeSeparators(appDir),
                 QDir::toNativeSeparators(extractDir));

        SHELLEXECUTEINFOW sei;
        ZeroMemory(&sei, sizeof(sei));
        sei.cbSize = sizeof(sei);
        sei.fMask = SEE_MASK_FLAG_NO_UI;
        sei.lpVerb = L"runas";
        sei.lpFile = L"cmd.exe";
        sei.lpParameters = reinterpret_cast<LPCWSTR>(params.utf16());
        sei.nShow = SW_HIDE;

        if (!ShellExecuteExW(&sei)) {
            const DWORD err = GetLastError();
            QFile::remove(batPath);
            if (err == ERROR_CANCELLED) {
                if (errorMsg) *errorMsg = "安装目录位于系统保护路径，需要管理员授权才能写入。\n您取消了管理员授权 (UAC)，更新未执行。";
            } else {
                if (errorMsg) *errorMsg = QString("无法请求管理员授权执行升级脚本 (错误码 %1)").arg(err);
            }
            return false;
        }

        qDebug() << "[Update] UAC 提权更新脚本已启动，准备退出旧程序";
        return true;
    }
#endif

    bool started = QProcess::startDetached("cmd.exe", args);
    if (!started) {
        QFile::remove(batPath);
        if (errorMsg) *errorMsg = "无法启动外部升级进程 (cmd.exe)";
        return false;
    }

    qDebug() << "[Update] 自升级批处理已成功启动，准备退出旧程序";
    return true;
}
