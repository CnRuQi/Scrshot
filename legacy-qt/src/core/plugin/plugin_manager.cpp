#include "plugin_manager.h"
#include "../translation/translation_plugin_manager.h"
#include "../network/network_proxy_manager.h"
#include <QCoreApplication>
#include <QDir>
#include <QDirIterator>
#include <QFileInfo>
#include <QProcess>
#include <QProcessEnvironment>
#include <QNetworkRequest>
#include <QThreadPool>
#include <QMetaObject>
#include <QTimer>
#include <QDebug>

PluginManager& PluginManager::instance()
{
    static PluginManager mgr;
    return mgr;
}

PluginManager::PluginManager(QObject* parent)
    : QObject(parent)
{
    m_nam = std::make_unique<QNetworkAccessManager>(this);

    // 监听网络代理变动，即时清理缓存套接字池
    connect(&NetworkProxyManager::instance(), &NetworkProxyManager::proxyConfigChanged, this, [this]() {
        if (m_nam) {
            m_nam->clearConnectionCache();
            qDebug() << "[PluginManager] 已响应代理配置变动，刷新连接池缓存";
        }
    });

    initCatalog();
    refreshAllStatus();
}

void PluginManager::initCatalog()
{
    m_plugins.clear();

    // 1. RapidOCR 高精度离线文字识别核心引擎
    PluginInfo ocrCore;
    ocrCore.id = "rapidocr-engine";
    ocrCore.name = "RapidOCR 高精度离线文字识别引擎";
    ocrCore.category = "文字识别";
    ocrCore.iconEmoji = "🔍";
    ocrCore.iconPath = ":/icons/toolbar/tool_ocr.svg";
    ocrCore.description = "基于 ONNX Runtime 与 PaddleOCR 的纯本地高精度离线文字识别引擎，支持中英文排版、旋转方向纠正与精准坐标提取。";
    ocrCore.sizeDisplay = "74 MB";
    ocrCore.sizeBytes = 77699733;
    ocrCore.downloadUrl = "https://github.com/CnRuQi/Scrshot/releases/download/plugins/scrshot-plugin-rapidocr-engine.zip";
    ocrCore.installSubdir = "plugins/ocr";
    ocrCore.checkRelativeFile = "RapidOCR-json.exe";
    m_plugins.append(ocrCore);

    // 2. 核心离线中英神经网络机器翻译扩展包
    PluginInfo transZhEn;
    transZhEn.id = "translation-en-zh";
    transZhEn.name = "离线中英双向神经网络翻译扩展包";
    transZhEn.category = "离线翻译";
    transZhEn.iconEmoji = "🌐";
    transZhEn.iconPath = ":/icons/ui/ui_globe.svg";
    transZhEn.description = "基于轻量级神经网络翻译模型，提供中英双向高精度、毫秒级出字的纯本地翻译能力。0 联网请求，商业机密与私有代码 100% 隐私安全。";
    transZhEn.sizeDisplay = "45 KB";
    transZhEn.sizeBytes = 46035;
    transZhEn.downloadUrl = "https://github.com/CnRuQi/Scrshot/releases/download/plugins/scrshot-plugin-translation-en-zh.zip";
    transZhEn.installSubdir = "plugins/translation";
    transZhEn.checkRelativeFile = "translator-engine.exe";
    m_plugins.append(transZhEn);

    // 3. GIF 动态高帧率录屏扩展包 (可选插件，保持主程序仅 21MB 轻量)
    PluginInfo gifRec;
    gifRec.id = "gif-recorder";
    gifRec.name = "GIF 动态高帧率录屏扩展包";
    gifRec.category = "录屏扩展";
    gifRec.iconEmoji = "🎬";
    gifRec.iconPath = ":/icons/toolbar/tool_gif.svg";
    gifRec.description = "为 Scrshot 扩展区域/全屏动态 GIF 高速录制功能，支持自定义帧率、框选录制与动图导出。";
    gifRec.sizeDisplay = "16 KB";
    gifRec.sizeBytes = 16328;
    gifRec.downloadUrl = "https://github.com/CnRuQi/Scrshot/releases/download/plugins/scrshot-plugin-gif-recorder.zip";
    gifRec.installSubdir = "plugins/recorder";
    gifRec.checkRelativeFile = "gif-recorder.exe";
    m_plugins.append(gifRec);

    // 4. RapidLaTeXOCR 离线公式识别核心引擎
    PluginInfo latexOcr;
    latexOcr.id = "latex-ocr-engine";
    latexOcr.name = "RapidLaTeXOCR 离线数学公式识别引擎";
    latexOcr.category = "公式识别";
    latexOcr.iconEmoji = "∑";
    latexOcr.iconPath = ":/icons/toolbar/tool_formula.svg";
    latexOcr.description = "纯本地离线数学公式识别引擎，支持分式、根号、微积分、矩阵等结构化公式提取并输出 LaTeX 与 MathML 代码，断网可用，0 联网隐私保护。";
    latexOcr.sizeDisplay = "157 MB";
    latexOcr.sizeBytes = 164191100;
    latexOcr.downloadUrl = "https://github.com/CnRuQi/Scrshot/releases/download/plugins/scrshot-plugin-latex-ocr.zip";
    latexOcr.installSubdir = "plugins/latex_ocr";
    latexOcr.checkRelativeFile = "rapid_latex_ocr.exe";
    m_plugins.append(latexOcr);
}

QList<PluginInfo> PluginManager::plugins() const
{
    return m_plugins;
}

PluginInfo PluginManager::pluginInfo(const QString& id) const
{
    for (const auto& item : m_plugins) {
        if (item.id == id) return item;
    }
    return PluginInfo();
}

QString PluginManager::pluginRootDir() const
{
    QString appDir = QCoreApplication::applicationDirPath();
    return QDir::toNativeSeparators(appDir + "/plugins");
}

void PluginManager::refreshAllStatus()
{
    for (auto& item : m_plugins) {
        // 如果当前正在下载中或解压中，不重置状态
        if (item.status != PluginStatus::Downloading && item.status != PluginStatus::Extracting) {
            updateSinglePluginStatus(item);
        }
    }
    emit pluginsRefreshed();
}

void PluginManager::updateSinglePluginStatus(PluginInfo& info)
{
    QString appDir = QCoreApplication::applicationDirPath();
    QString targetDirPath = appDir + "/" + info.installSubdir;
    QString targetFilePath = targetDirPath + "/" + info.checkRelativeFile;

    bool isInstalled = false;

    if (info.id == "translation-en-zh") {
        // 对翻译核心插件，检查标准目录及任何解压生成的带包名目录 (如 scrshot-plugin-translation-en-zh)
        if (QFile::exists(targetFilePath) ||
            QFile::exists(appDir + "/plugins/scrshot-plugin-translation-en-zh/translator-engine.exe") ||
            QFile::exists(targetDirPath + "/offline-translator.exe") ||
            QFile::exists(targetDirPath + "/ctranslate2-runner.exe") ||
            QDir(targetDirPath + "/models").exists()) {
            isInstalled = true;
        } else {
            // 智能动态递归容错：遍历 plugins/ 下任意层级子目录
            QStringList searchRoots = { appDir + "/plugins", "plugins" };
            QStringList targets = { "translator-engine.exe", "offline-translator.exe", "ctranslate2-runner.exe" };
            for (const auto& root : searchRoots) {
                if (QDir(root).exists()) {
                    QDirIterator it(root, targets, QDir::Files, QDirIterator::Subdirectories);
                    if (it.hasNext()) {
                        isInstalled = true;
                        break;
                    }
                }
            }
        }
    } else if (info.id == "rapidocr-engine") {
        // 对 RapidOCR 核心插件，检查标准目录、解压带包名目录及 rapidocr 原生目录
        if (QFile::exists(targetFilePath) ||
            QFile::exists(appDir + "/plugins/scrshot-plugin-rapidocr-engine/RapidOCR-json.exe") ||
            QFile::exists(appDir + "/plugins/scrshot-plugin-rapidocr-engine/rapidocr.exe") ||
            QFile::exists(appDir + "/plugins/ocr/RapidOCR-json.exe") ||
            QFile::exists(appDir + "/plugins/ocr/rapidocr.exe") ||
            QFile::exists(appDir + "/rapidocr/RapidOCR-json.exe") ||
            QFile::exists(appDir + "/rapidocr/rapidocr.exe")) {
            isInstalled = true;
        } else {
            // 智能动态递归容错：遍历 plugins/ 下任意层级子目录
            QStringList searchRoots = { appDir + "/plugins", "plugins" };
            QStringList targets = { "RapidOCR-json.exe", "rapidocr.exe" };
            for (const auto& root : searchRoots) {
                if (QDir(root).exists()) {
                    QDirIterator it(root, targets, QDir::Files, QDirIterator::Subdirectories);
                    if (it.hasNext()) {
                        isInstalled = true;
                        break;
                    }
                }
            }
        }
    } else if (info.id == "latex-ocr-engine") {
        if (QFile::exists(targetFilePath) ||
            QFile::exists(appDir + "/plugins/scrshot-plugin-latex-ocr/rapid_latex_ocr.exe") ||
            QFile::exists(appDir + "/plugins/latex_ocr/rapid_latex_ocr.exe") ||
            QFile::exists(appDir + "/plugins/latex_ocr/latex_ocr.exe")) {
            isInstalled = true;
        } else {
            QStringList searchRoots = { appDir + "/plugins", "plugins" };
            QStringList targets = { "rapid_latex_ocr.exe", "latex_ocr.exe", "latex-ocr.exe" };
            for (const auto& root : searchRoots) {
                if (QDir(root).exists()) {
                    QDirIterator it(root, targets, QDir::Files, QDirIterator::Subdirectories);
                    if (it.hasNext()) {
                        isInstalled = true;
                        break;
                    }
                }
            }
        }
    } else {
        if (QFile::exists(targetFilePath) || QDir(targetFilePath).exists() ||
            QFile::exists(appDir + "/plugins/scrshot-plugin-gif-recorder/gif-recorder.exe") ||
            QFile::exists(appDir + "/plugins/recorder/gif-recorder.exe")) {
            isInstalled = true;
        } else {
            QStringList searchRoots = { appDir + "/plugins", "plugins" };
            for (const auto& root : searchRoots) {
                if (QDir(root).exists()) {
                    QDirIterator it(root, QStringList() << info.checkRelativeFile, QDir::Files, QDirIterator::Subdirectories);
                    if (it.hasNext()) {
                        isInstalled = true;
                        break;
                    }
                }
            }
        }
    }

    if (isInstalled) {
        info.status = PluginStatus::Installed;
        info.statusMessage = "已安装并就绪";
        info.progressPercent = 100;
    } else {
        info.status = PluginStatus::NotInstalled;
        info.statusMessage = "未安装";
        info.progressPercent = 0;
    }
}

void PluginManager::installPlugin(const QString& id)
{
    int index = -1;
    for (int i = 0; i < m_plugins.size(); ++i) {
        if (m_plugins[i].id == id) {
            index = i;
            break;
        }
    }
    if (index == -1) return;

    PluginInfo& info = m_plugins[index];
    if (info.status == PluginStatus::Downloading || info.status == PluginStatus::Extracting) {
        return;
    }
    if (info.downloadUrl.trimmed().isEmpty()) {
        info.status = PluginStatus::NotInstalled;
        info.statusMessage = "未配置在线下载源，请使用「本地导入 ZIP」安装";
        emit pluginStatusChanged(id, info.status, info.statusMessage);
        return;
    }

    info.status = PluginStatus::Downloading;
    info.progressPercent = 0;
    info.downloadedBytes = 0;
    info.totalBytes = info.sizeBytes;
    info.statusMessage = "正在建立高速连接...";
    emit pluginStatusChanged(id, PluginStatus::Downloading, info.statusMessage);

    QString tempZip = QDir::tempPath() + QString("/scrshot_plugin_%1.zip").arg(id);
    if (QFile::exists(tempZip)) {
        QFile::remove(tempZip);
    }

    auto* file = new QFile(tempZip, this);
    if (!file->open(QIODevice::WriteOnly)) {
        info.status = PluginStatus::Failed;
        info.statusMessage = "无法创建临时下载文件";
        emit pluginStatusChanged(id, PluginStatus::Failed, info.statusMessage);
        delete file;
        return;
    }

    m_activeFiles[id] = file;

    // 直接使用 GitHub Releases 资产地址（CnRuQi/Scrshot），不再经过第三方镜像
    QString reqUrl = info.downloadUrl.trimmed();

    QNetworkRequest request;
    request.setUrl(QUrl(reqUrl));
    request.setAttribute(QNetworkRequest::RedirectPolicyAttribute, QNetworkRequest::NoLessSafeRedirectPolicy);
    request.setAttribute(QNetworkRequest::Http2AllowedAttribute, false); // GitHub release-assets 的 HTTP/2 连接在部分网络下会 15s 无响应，用 HTTP/1.1 直连
    request.setTransferTimeout(60000); // 无数据 60 秒才判定超时（Qt 会在每次收到数据后重置计时）
    request.setHeader(QNetworkRequest::UserAgentHeader,
        QString("Scrshot-App/%1 (Windows x64)").arg(QCoreApplication::applicationVersion()));

    QNetworkReply* reply = m_nam->get(request);
    m_activeReplies[id] = reply;

    // 60 秒无数据才判定超时（收到任何数据就重新计时，避免小文件/慢网络被 15 秒误杀）
    auto* connWatchdog = new QTimer(reply);
    connWatchdog->setSingleShot(true);
    connect(connWatchdog, &QTimer::timeout, this, [this, id, reply]() {
        if (m_activeReplies.contains(id) && m_activeReplies[id] == reply && reply->isRunning()) {
            qWarning() << "[PluginManager] 插件下载连接 60 秒无响应，主动中断:" << id;
            reply->abort();
        }
    });
    connWatchdog->start(60000);
    connect(reply, &QNetworkReply::readyRead, connWatchdog, [connWatchdog]() { connWatchdog->start(60000); });

    QElapsedTimer timer;
    timer.start();
    m_speedTimers[id] = timer;
    m_lastBytes[id] = 0;

    connect(reply, &QNetworkReply::readyRead, this, [this, id, reply]() {
        if (m_activeReplies.value(id) != reply) {
            return;
        }
        if (reply->error() != QNetworkReply::NoError) return; // 已 abort 的 QSslSocket 不再写
        QFile* activeFile = m_activeFiles.value(id, nullptr);
        if (activeFile && activeFile->isOpen()) {
            activeFile->write(reply->readAll());
        }
    });

    connect(reply, &QNetworkReply::downloadProgress, this, [this, id, reply, connWatchdog](qint64 bytesReceived, qint64 bytesTotal) {
        if (m_activeReplies.value(id) != reply) {
            return;
        }
        connWatchdog->start(60000);
        int idx = -1;
        for (int i = 0; i < m_plugins.size(); ++i) {
            if (m_plugins[i].id == id) {
                idx = i;
                break;
            }
        }
        if (idx == -1) return;

        PluginInfo& p = m_plugins[idx];
        p.downloadedBytes = bytesReceived;
        if (bytesTotal > 0) {
            p.totalBytes = bytesTotal;
            p.progressPercent = static_cast<int>((bytesReceived * 100) / bytesTotal);
        } else if (p.sizeBytes > 0) {
            p.progressPercent = qBound(0, static_cast<int>((bytesReceived * 100) / p.sizeBytes), 99);
        }

        double speedMBs = 0.0;
        if (m_speedTimers.contains(id)) {
            qint64 elapsedMs = m_speedTimers[id].elapsed();
            if (elapsedMs > 500) {
                qint64 delta = bytesReceived - m_lastBytes[id];
                speedMBs = (delta / (1024.0 * 1024.0)) / (elapsedMs / 1000.0);
                m_speedTimers[id].restart();
                m_lastBytes[id] = bytesReceived;
                p.speedBytesPerSec = speedMBs;
            }
        }

        emit pluginProgressChanged(id, p.progressPercent, bytesReceived, p.totalBytes, p.speedBytesPerSec);
    });

    connect(reply, &QNetworkReply::finished, this, [this, id, reply, tempZip]() {
        reply->deleteLater();
        if (m_activeReplies.value(id) != reply) {
            return;
        }
        m_activeReplies.remove(id);
        m_speedTimers.remove(id);
        m_lastBytes.remove(id);

        if (QFile* activeFile = m_activeFiles.take(id)) {
            if (activeFile->isOpen()) {
                activeFile->flush();
                activeFile->close();
            }
            delete activeFile;
        }

        int idx = -1;
        for (int i = 0; i < m_plugins.size(); ++i) {
            if (m_plugins[i].id == id) {
                idx = i;
                break;
            }
        }
        if (idx == -1) return;
        PluginInfo& p = m_plugins[idx];

        int httpCode = reply->attribute(QNetworkRequest::HttpStatusCodeAttribute).toInt();
        if (reply->error() != QNetworkReply::NoError || (httpCode >= 400 && httpCode < 600)) {
            QFile::remove(tempZip);
            p.status = PluginStatus::Failed;
            if (reply->error() == QNetworkReply::OperationCanceledError) {
                p.statusMessage = "下载连接超时 (60秒无响应)，请重新点击重试";
            } else if (reply->error() == QNetworkReply::ConnectionRefusedError) {
                p.statusMessage = "代理服务器连接被拒绝，请确认本地代理服务 (如 127.0.0.1:7890) 已启动并正在监听";
            } else if (httpCode == 404 || reply->error() == QNetworkReply::ContentNotFoundError) {
                p.statusMessage = "下载失败 (HTTP 404): 远端 Releases 尚未上传该扩展包，请先发布资产或在本地放入 plugins/ 目录";
            } else if (reply->error() == QNetworkReply::TimeoutError || reply->error() == QNetworkReply::HostNotFoundError) {
                p.statusMessage = QString("网络连接受限: %1 (请检查网络或在设置中配置有效代理)").arg(reply->errorString());
            } else {
                p.statusMessage = QString("下载异常: HTTP %1 - %2").arg(httpCode).arg(reply->errorString());
            }
            emit pluginStatusChanged(id, PluginStatus::Failed, p.statusMessage);
            return;
        }

        // 下载完成，进入解压阶段
        p.status = PluginStatus::Extracting;
        p.statusMessage = "下载完成，正在自动解压部署中...";
        emit pluginStatusChanged(id, PluginStatus::Extracting, p.statusMessage);

        QString appDir = QCoreApplication::applicationDirPath();
        QString destDir = appDir + "/" + p.installSubdir;

        QThreadPool::globalInstance()->start([this, id, tempZip, destDir]() {
            bool ok = extractZipArchive(tempZip, destDir);
            QFile::remove(tempZip);

            QMetaObject::invokeMethod(this, [this, id, ok]() {
                int i = -1;
                for (int k = 0; k < m_plugins.size(); ++k) {
                    if (m_plugins[k].id == id) {
                        i = k;
                        break;
                    }
                }
                if (i == -1) return;

                PluginInfo& info = m_plugins[i];
                if (ok) {
                    // 解压成功 ≠ 安装成功：必须实际检测到插件核心文件才标记已安装
                    updateSinglePluginStatus(info);
                    if (info.status == PluginStatus::Installed) {
                        info.progressPercent = 100;
                        info.statusMessage = "已安装并热加载就绪";
                        emit pluginStatusChanged(id, PluginStatus::Installed, info.statusMessage);
                        TranslationPluginManager::instance().refreshPlugins();
                    } else {
                        info.status = PluginStatus::Failed;
                        info.statusMessage = "解压完成但未检测到插件核心文件，请检查压缩包内容";
                        emit pluginStatusChanged(id, PluginStatus::Failed, info.statusMessage);
                    }
                } else {
                    info.status = PluginStatus::Failed;
                    info.statusMessage = "自动解压失败，请检查目录权限或手动解压。";
                    emit pluginStatusChanged(id, PluginStatus::Failed, info.statusMessage);
                }
            }, Qt::QueuedConnection);
        });
    });
}

void PluginManager::cancelDownload(const QString& id)
{
    if (m_activeReplies.contains(id)) {
        QNetworkReply* reply = m_activeReplies.take(id);
        reply->disconnect(this);
        reply->abort();
        reply->deleteLater();
    }
    if (QFile* file = m_activeFiles.take(id)) {
        if (file->isOpen()) {
            file->close();
        }
        file->remove();
        delete file;
    }
    m_speedTimers.remove(id);
    m_lastBytes.remove(id);

    for (auto& item : m_plugins) {
        if (item.id == id) {
            updateSinglePluginStatus(item);
            emit pluginStatusChanged(id, item.status, "已取消下载");
            break;
        }
    }
}

bool PluginManager::installFromLocalZip(const QString& zipPath, const QString& targetPluginId)
{
    if (!QFile::exists(zipPath)) return false;

    QString resolvedId = targetPluginId.trimmed();
    if (resolvedId.isEmpty()) {
        QString fileName = QFileInfo(zipPath).fileName().toLower();
        // 注意：latex 必须在 ocr 之前判断，避免 latex-ocr 被误判为 rapidocr
        if (fileName.contains("latex")) {
            resolvedId = "latex-ocr-engine";
        } else if (fileName.contains("trans")) {
            resolvedId = "translation-en-zh";
        } else if (fileName.contains("gif") || fileName.contains("record")) {
            resolvedId = "gif-recorder";
        } else if (fileName.contains("ocr") || fileName.contains("rapidocr")) {
            resolvedId = "rapidocr-engine";
        }
    }

    int idx = -1;
    if (!resolvedId.isEmpty()) {
        for (int i = 0; i < m_plugins.size(); ++i) {
            if (m_plugins[i].id == resolvedId) {
                idx = i;
                break;
            }
        }
    }

    QString appDir = QCoreApplication::applicationDirPath();
    if (idx == -1) {
        // 无法明确归属单一插件时，解压至 plugins/ 根目录并重新扫描识别实际插件
        QString destDir = appDir + "/plugins";
        bool ok = extractZipArchive(zipPath, destDir);
        if (ok) {
            refreshAllStatus();
            TranslationPluginManager::instance().refreshPlugins();
        }
        return ok;
    }

    PluginInfo& p = m_plugins[idx];
    p.status = PluginStatus::Extracting;
    p.statusMessage = "正在解压本地 ZIP 扩展包...";
    emit pluginStatusChanged(p.id, PluginStatus::Extracting, p.statusMessage);

    QString destDir = appDir + "/" + p.installSubdir;

    bool ok = extractZipArchive(zipPath, destDir);
    if (ok) {
        updateSinglePluginStatus(p);
        refreshAllStatus();
        TranslationPluginManager::instance().refreshPlugins();
        if (p.status == PluginStatus::Installed) {
            p.statusMessage = "已成功导入本地插件并热加载";
            p.progressPercent = 100;
            emit pluginStatusChanged(p.id, PluginStatus::Installed, p.statusMessage);
            return true;
        }
        p.status = PluginStatus::Failed;
        p.statusMessage = "压缩包已解压，但未检测到对应插件核心文件";
        emit pluginStatusChanged(p.id, PluginStatus::Failed, p.statusMessage);
        return false;
    } else {
        p.status = PluginStatus::Failed;
        p.statusMessage = "本地 ZIP 解压失败，请检查压缩包是否完整";
        emit pluginStatusChanged(p.id, PluginStatus::Failed, p.statusMessage);
        return false;
    }
}

bool PluginManager::uninstallPlugin(const QString& id)
{
    int index = -1;
    for (int i = 0; i < m_plugins.size(); ++i) {
        if (m_plugins[i].id == id) {
            index = i;
            break;
        }
    }
    if (index == -1) return false;

    PluginInfo& info = m_plugins[index];
    QString appDir = QCoreApplication::applicationDirPath();
    QString targetDir = appDir + "/" + info.installSubdir;

    bool removed = false;
    QDir dir(targetDir);

    if (info.id == "translation-en-zh") {
        // 清理 translation 目录下的可执行文件和模型文件
        if (dir.exists()) {
            QDir modelsDir(targetDir + "/models");
            if (modelsDir.exists()) modelsDir.removeRecursively();
            QFile::remove(targetDir + "/translator-engine.exe");
            QFile::remove(targetDir + "/offline-translator.exe");
            QFile::remove(targetDir + "/ctranslate2-runner.exe");
            QFile::remove(targetDir + "/config.json");
            removed = true;
        }
    } else if (info.id == "rapidocr-engine") {
        if (dir.exists()) {
            QFile::remove(targetDir + "/RapidOCR-json.exe");
            QFile::remove(targetDir + "/rapidocr.exe");
            removed = true;
        }
        QDir oldDir(appDir + "/rapidocr");
        if (oldDir.exists()) {
            QFile::remove(appDir + "/rapidocr/RapidOCR-json.exe");
            QFile::remove(appDir + "/rapidocr/rapidocr.exe");
            removed = true;
        }
    } else {
        QString checkFile = targetDir + "/" + info.checkRelativeFile;
        if (QFile::exists(checkFile)) {
            QFile::remove(checkFile);
            removed = true;
        } else if (QDir(checkFile).exists()) {
            QDir(checkFile).removeRecursively();
            removed = true;
        }
    }

    updateSinglePluginStatus(info);
    info.status = PluginStatus::NotInstalled;
    info.statusMessage = "已卸载";
    info.progressPercent = 0;
    emit pluginStatusChanged(id, PluginStatus::NotInstalled, info.statusMessage);

    // 热重载翻译插件管理器
    TranslationPluginManager::instance().refreshPlugins();

    return removed;
}

bool PluginManager::extractZipArchive(const QString& zipPath, const QString& destDir)
{
    QDir().mkpath(destDir);

    // 方案 1: Windows 10/11 内置的高性能 bsdtar (无任何外部依赖，极速秒解)
    QProcess process;
    QStringList args;
    args << "-xf" << QDir::toNativeSeparators(zipPath)
         << "-C" << QDir::toNativeSeparators(destDir);

    process.start("tar.exe", args);
    if (process.waitForFinished(60000) && process.exitCode() == 0) {
        return true;
    }

    // 方案 2: 若 tar 异常，优雅降级为 PowerShell Expand-Archive（通过环境变量传参避免注入）
    QProcess ps;
    QProcessEnvironment env = QProcessEnvironment::systemEnvironment();
    env.insert("SCRSHOT_ZIP_PATH", QDir::toNativeSeparators(zipPath));
    env.insert("SCRSHOT_DEST_DIR", QDir::toNativeSeparators(destDir));
    ps.setProcessEnvironment(env);
    QString psCmd = "Expand-Archive -LiteralPath $env:SCRSHOT_ZIP_PATH -DestinationPath $env:SCRSHOT_DEST_DIR -Force";
    ps.start("powershell.exe", {"-NoProfile", "-NonInteractive", "-Command", psCmd});
    if (ps.waitForFinished(90000) && ps.exitCode() == 0) {
        return true;
    }

    return false;
}
