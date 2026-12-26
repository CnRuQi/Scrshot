#include "update_dialog.h"
#include "../../core/theme_manager.h"
#include <QDesktopServices>
#include <QMessageBox>
#include <QCoreApplication>
#include <QProcess>
#include <QDir>

UpdateDialog::UpdateDialog(const UpdateInfo& info, QWidget* parent)
    : QDialog(parent)
    , m_info(info)
{
    setupUi();
    applyTheme();

    connect(&UpdateManager::instance(), &UpdateManager::downloadProgress, this, &UpdateDialog::onDownloadProgress);
    connect(&UpdateManager::instance(), &UpdateManager::downloadFinished, this, &UpdateDialog::onDownloadFinished);
    connect(&UpdateManager::instance(), &UpdateManager::downloadFailed, this, &UpdateDialog::onDownloadFailed);
}

UpdateDialog::~UpdateDialog()
{
    if (m_isDownloading) {
        UpdateManager::instance().cancelDownload();
    }
}

void UpdateDialog::setupUi()
{
    setWindowTitle(QStringLiteral("检查更新 - Scrshot"));
    setFixedSize(560, 500);
    setWindowFlags(windowFlags() & ~Qt::WindowContextHelpButtonHint);

    auto* mainLayout = new QVBoxLayout(this);
    mainLayout->setContentsMargins(24, 22, 24, 20);
    mainLayout->setSpacing(12);

    // 1. 顶部标题与版本对比信息
    auto* headerLayout = new QVBoxLayout();
    headerLayout->setSpacing(4);

    m_titleLabel = new QLabel(QStringLiteral("发现新版本 Scrshot v%1").arg(m_info.version), this);
    m_titleLabel->setObjectName(QStringLiteral("updateTitle"));
    headerLayout->addWidget(m_titleLabel);

    double sizeMb = m_info.sizeBytes > 0 ? (m_info.sizeBytes / (1024.0 * 1024.0)) : 0.0;
    m_subTitleLabel = new QLabel(
        QStringLiteral("当前已安装 v%1  →  最新版本 v%2  ·  更新包 %3 MB")
            .arg(QCoreApplication::applicationVersion(), m_info.version)
            .arg(sizeMb, 0, 'f', 1),
        this
    );
    m_subTitleLabel->setObjectName(QStringLiteral("updateSub"));
    headerLayout->addWidget(m_subTitleLabel);

    m_sourceLabel = new QLabel(QStringLiteral(
        "下载源：<a href=\"https://github.com/CnRuQi/Scrshot/releases\">GitHub · CnRuQi/Scrshot</a>"), this);
    m_sourceLabel->setObjectName(QStringLiteral("updateSource"));
    m_sourceLabel->setOpenExternalLinks(true);
    m_sourceLabel->setTextInteractionFlags(Qt::TextBrowserInteraction);
    headerLayout->addWidget(m_sourceLabel);

    mainLayout->addLayout(headerLayout);

    // 2. 更新日志查看区
    m_notesTitle = new QLabel(QStringLiteral("更新日志"), this);
    m_notesTitle->setObjectName(QStringLiteral("updateNotesTitle"));
    mainLayout->addWidget(m_notesTitle);

    m_notesBrowser = new QTextBrowser(this);
    m_notesBrowser->setOpenExternalLinks(true);
    if (!m_info.releaseNotes.trimmed().isEmpty()) {
        m_notesBrowser->setMarkdown(m_info.releaseNotes);
    } else {
        m_notesBrowser->setPlainText(QStringLiteral("Scrshot v%1 更新。").arg(m_info.version));
    }
    mainLayout->addWidget(m_notesBrowser, 1);

    // 3. 下载进度条区域 (初始隐藏)
    m_progressContainer = new QWidget(this);
    auto* progLayout = new QVBoxLayout(m_progressContainer);
    progLayout->setContentsMargins(0, 0, 0, 0);
    progLayout->setSpacing(4);

    m_progressBar = new QProgressBar(m_progressContainer);
    m_progressBar->setRange(0, 100);
    m_progressBar->setValue(0);
    m_progressBar->setTextVisible(true);
    m_progressBar->setFixedHeight(16);
    progLayout->addWidget(m_progressBar);

    m_progressStatusLabel = new QLabel(QStringLiteral("正在建立连接..."), m_progressContainer);
    m_progressStatusLabel->setObjectName(QStringLiteral("updateProgressStatus"));
    progLayout->addWidget(m_progressStatusLabel);

    m_progressContainer->setVisible(false);
    mainLayout->addWidget(m_progressContainer);

    // 4. 底部动作栏
    auto* btnLayout = new QHBoxLayout();
    btnLayout->setSpacing(10);

    m_manualBtn = new QPushButton(QStringLiteral("打开 GitHub 发布页"), this);
    m_manualBtn->setCursor(Qt::PointingHandCursor);
    m_manualBtn->setToolTip(QStringLiteral("打开 GitHub Releases 页面手动下载更新包"));
    btnLayout->addWidget(m_manualBtn);

    btnLayout->addStretch();

    m_cancelBtn = new QPushButton(QStringLiteral("稍后提醒"), this);
    m_cancelBtn->setCursor(Qt::PointingHandCursor);
    btnLayout->addWidget(m_cancelBtn);

    m_updateBtn = new QPushButton(QStringLiteral("立即更新"), this);
    m_updateBtn->setObjectName(QStringLiteral("updatePrimaryBtn"));
    m_updateBtn->setCursor(Qt::PointingHandCursor);
    btnLayout->addWidget(m_updateBtn);

    mainLayout->addLayout(btnLayout);

    connect(m_updateBtn, &QPushButton::clicked, this, &UpdateDialog::onPrimaryClicked);
    connect(m_cancelBtn, &QPushButton::clicked, this, &UpdateDialog::onCancelClicked);
    connect(m_manualBtn, &QPushButton::clicked, this, &UpdateDialog::onManualDownloadClicked);
}

void UpdateDialog::applyTheme()
{
    const bool dark = ThemeManager::instance().isDarkMode();
    const QString canvas = dark ? QStringLiteral("#0D0D0F") : QStringLiteral("#F7F7F7");
    const QString card = dark ? QStringLiteral("#1C1C1E") : QStringLiteral("#FFFFFF");
    const QString border = dark ? QStringLiteral("#2C2C30") : QStringLiteral("#EAEAEF");
    const QString text = dark ? QStringLiteral("#F2F2F5") : QStringLiteral("#1A1A1A");
    const QString sub = dark ? QStringLiteral("#A0A0A8") : QStringLiteral("#666666");
    const QString accent = dark ? QStringLiteral("#4C91FF") : QStringLiteral("#3482FF");
    const QString accentHover = dark ? QStringLiteral("#3A82F6") : QStringLiteral("#2270F0");
    const QString accentPressed = dark ? QStringLiteral("#256CE0") : QStringLiteral("#185ED6");
    const QString control = dark ? QStringLiteral("#262629") : QStringLiteral("#F0F0F3");
    const QString controlHover = dark ? QStringLiteral("#323236") : QStringLiteral("#E5E5EA");

    setStyleSheet(QStringLiteral(
        "QDialog { background-color: %1; color: %2; font-family: \"MiSans\", \"Segoe UI Variable\", \"Segoe UI\", \"Microsoft YaHei UI\", sans-serif; }"
        "QLabel { color: %2; }"
        "QLabel#updateTitle { font-size: 20px; font-weight: 700; }"
        "QLabel#updateSub { font-size: 12px; color: %4; }"
        "QLabel#updateSource { font-size: 12px; color: %5; }"
        "QLabel#updateNotesTitle { font-size: 13px; font-weight: 600; }"
        "QLabel#updateProgressStatus { font-size: 11px; color: %4; }"
        "QTextBrowser { background-color: %3; border: 1px solid %6; border-radius: 14px; padding: 10px 14px; color: %2; font-size: 13px; }"
        "QProgressBar { background-color: %6; border: none; border-radius: 8px; text-align: center; color: %2; font-size: 10px; min-height: 16px; }"
        "QProgressBar::chunk { background-color: %5; border-radius: 8px; }"
        "QPushButton { background-color: %7; color: %2; border: 1px solid %6; border-radius: 10px; padding: 7px 16px; font-size: 12px; font-weight: 600; }"
        "QPushButton:hover { background-color: %8; }"
        "QPushButton#updatePrimaryBtn { background-color: %5; color: #FFFFFF; border: 1px solid %5; padding: 7px 18px; }"
        "QPushButton#updatePrimaryBtn:hover { background-color: %9; border-color: %9; }"
        "QPushButton#updatePrimaryBtn:pressed { background-color: %10; border-color: %10; }"
        "QPushButton#updatePrimaryBtn:disabled { background-color: %6; color: %4; border-color: %6; }"
        "QPushButton:focus { border: 2px solid %5; }"
    ).arg(canvas, text, card, sub, accent, border, control, controlHover, accentHover, accentPressed));
}

void UpdateDialog::onPrimaryClicked()
{
    if (m_downloadReady) {
        onUpdateClicked();
    } else {
        onDownloadClicked();
    }
}

void UpdateDialog::onDownloadClicked()
{
    if (m_isDownloading || m_downloadReady) return;

    const double sizeMb = m_info.sizeBytes > 0 ? (m_info.sizeBytes / (1024.0 * 1024.0)) : 0.0;
    const auto reply = QMessageBox::question(
        this,
        QStringLiteral("确认从 GitHub 下载更新"),
        QStringLiteral("下载源：GitHub（CnRuQi/Scrshot）\n%1\n\n"
                       "更新包：%2\n版本：v%3\n大小：%4 MB\n\n"
                       "下载完成后，请点击「重启并更新」自动完成升级。是否继续？")
            .arg(QStringLiteral("https://github.com/CnRuQi/Scrshot/releases"))
            .arg(m_info.assetName.isEmpty() ? QStringLiteral("scrshot-windows-x64.zip") : m_info.assetName)
            .arg(m_info.version)
            .arg(sizeMb, 0, 'f', 1),
        QMessageBox::Yes | QMessageBox::No,
        QMessageBox::Yes);
    if (reply != QMessageBox::Yes) return;

    m_isDownloading = true;
    m_updateBtn->setEnabled(false);
    m_cancelBtn->setText(QStringLiteral("取消下载"));
    m_progressContainer->setVisible(true);
    m_progressBar->setValue(0);
    m_progressStatusLabel->setText(QStringLiteral("正在从 GitHub 下载更新包..."));

    UpdateManager::instance().startDownload(m_info);
}

void UpdateDialog::onUpdateClicked()
{
    if (!m_downloadReady || m_downloadedZipPath.isEmpty()) return;

    const bool needAdmin = !UpdateManager::instance().checkInstallDirWritePermission(nullptr);
    QString execError;
    if (!UpdateManager::instance().executeUpdaterAndRestart(m_downloadedZipPath, &execError)) {
        QMessageBox::warning(this, QStringLiteral("无法启动自动更新"),
            execError + QStringLiteral("\n\n您也可以点击「打开 GitHub 发布页」手动下载安装程序覆盖安装。"));
        return;
    }

    QMessageBox::information(
        this,
        QStringLiteral("即将重启并更新"),
        needAdmin
            ? QStringLiteral("管理员授权已通过！点击「确定」后 Scrshot 将退出，更新助手会自动替换文件并重启到最新版本。")
            : QStringLiteral("更新包已就绪，点击「确定」后 Scrshot 将退出，更新助手会自动替换文件并重启到最新版本。")
    );
    accept();
    QCoreApplication::quit();
}

void UpdateDialog::onCancelClicked()
{
    if (m_isDownloading) {
        UpdateManager::instance().cancelDownload();
        m_isDownloading = false;
        m_updateBtn->setEnabled(true);
        m_cancelBtn->setText(QStringLiteral("稍后提醒"));
        m_progressContainer->setVisible(false);
    } else {
        reject();
    }
}

void UpdateDialog::onManualDownloadClicked()
{
    QString targetUrl = m_info.downloadUrl;
    if (targetUrl.isEmpty()) {
        targetUrl = QStringLiteral("https://github.com/CnRuQi/Scrshot/releases/latest");
    }
    QDesktopServices::openUrl(QUrl(targetUrl));
}

void UpdateDialog::onDownloadProgress(qint64 received, qint64 total, double speedMBs)
{
    if (total > 0) {
        int percent = static_cast<int>((received * 100) / total);
        m_progressBar->setValue(percent);
        double recMb = received / (1024.0 * 1024.0);
        double totMb = total / (1024.0 * 1024.0);
        m_progressStatusLabel->setText(
            QStringLiteral("正在从 GitHub 下载: %1 MB / %2 MB (%3%) · 实时速度: %4 MB/s")
            .arg(recMb, 0, 'f', 1)
            .arg(totMb, 0, 'f', 1)
            .arg(percent)
            .arg(speedMBs, 0, 'f', 2)
        );
    } else {
        m_progressBar->setValue(0);
        double recMb = received / (1024.0 * 1024.0);
        m_progressStatusLabel->setText(QStringLiteral("已从 GitHub 下载: %1 MB (实时速度: %2 MB/s)").arg(recMb, 0, 'f', 1).arg(speedMBs, 0, 'f', 2));
    }
}

void UpdateDialog::onDownloadFinished(const QString& tempZipPath)
{
    m_isDownloading = false;
    m_downloadReady = true;
    m_downloadedZipPath = tempZipPath;
    m_progressBar->setValue(100);
    m_progressStatusLabel->setText(QStringLiteral("下载完成，点击「重启并更新」即可自动完成升级"));
    m_updateBtn->setEnabled(true);
    m_updateBtn->setText(QStringLiteral("重启并更新"));
    m_cancelBtn->setText(QStringLiteral("关闭"));
}

void UpdateDialog::onDownloadFailed(const QString& errorMsg)
{
    m_isDownloading = false;
    m_updateBtn->setEnabled(true);
    m_cancelBtn->setText(QStringLiteral("稍后提醒"));
    m_progressStatusLabel->setText(QStringLiteral("下载失败"));

    QMessageBox::warning(this, QStringLiteral("下载更新失败"),
                         errorMsg + QStringLiteral("\n\n请检查网络连接或在设置中配置自定义网络代理后重试。"));
}
