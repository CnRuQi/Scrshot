#include "plugin_market_dialog.h"
#include "../../core/theme_manager.h"
#include "../common/svg_icon_helper.h"
#include <QDesktopServices>
#include <QFileDialog>
#include <QUrl>
#include <QDir>
#include <QMessageBox>
#include <QPointer>

namespace {
constexpr const char* kMiuixFont = "'MiSans', 'Segoe UI Variable', 'Segoe UI', 'Microsoft YaHei UI', sans-serif";
}

// -------------------------------------------------------------
// PluginCardWidget: 单个扩展插件卡片组件
// -------------------------------------------------------------
PluginCardWidget::PluginCardWidget(const PluginInfo& info, QWidget* parent)
    : QWidget(parent)
    , m_info(info)
{
    setupUi();
    applyTheme();
}

QString PluginCardWidget::resolvedIconPath() const
{
    if (!m_info.iconPath.isEmpty()) {
        return m_info.iconPath;
    }
    const QString idLower = m_info.id.toLower();
    if (idLower.contains("latex") || idLower.contains("formula") || m_info.category.contains("公式")) {
        return ":/icons/toolbar/tool_formula.svg";
    }
    if (idLower.contains("gif") || idLower.contains("record") || m_info.category.contains("录屏")) {
        return ":/icons/toolbar/tool_gif.svg";
    }
    if (idLower.contains("trans") || m_info.category.contains("翻译")) {
        return ":/icons/ui/ui_globe.svg";
    }
    return ":/icons/toolbar/tool_ocr.svg";
}

void PluginCardWidget::setupUi()
{
    setObjectName("pluginCard");
    setAttribute(Qt::WA_StyledBackground, true);

    auto* cardLayout = new QVBoxLayout(this);
    cardLayout->setContentsMargins(16, 14, 16, 14);
    cardLayout->setSpacing(10);

    // 顶部行：SVG 图标容器 + 标题 + 分类胶囊 + 大小 + 状态 + 操作按钮
    auto* topRow = new QHBoxLayout();
    topRow->setSpacing(12);

    m_iconLabel = new QLabel(this);
    m_iconLabel->setObjectName("pluginIconBadge");
    m_iconLabel->setFixedSize(44, 44);
    m_iconLabel->setAlignment(Qt::AlignCenter);
    m_iconLabel->setAttribute(Qt::WA_StyledBackground, true);
    topRow->addWidget(m_iconLabel, 0, Qt::AlignVCenter);

    auto* titleLayout = new QVBoxLayout();
    titleLayout->setSpacing(4);

    auto* titleLine = new QHBoxLayout();
    titleLine->setSpacing(8);

    m_titleLabel = new QLabel(m_info.name, this);
    titleLine->addWidget(m_titleLabel, 0, Qt::AlignVCenter);

    m_categoryBadge = new QLabel(m_info.category, this);
    titleLine->addWidget(m_categoryBadge, 0, Qt::AlignVCenter);

    m_sizeLabel = new QLabel(QString("大小 %1").arg(m_info.sizeDisplay), this);
    titleLine->addWidget(m_sizeLabel, 0, Qt::AlignVCenter);

    titleLine->addStretch();
    titleLayout->addLayout(titleLine);

    m_descLabel = new QLabel(m_info.description, this);
    m_descLabel->setWordWrap(true);
    titleLayout->addWidget(m_descLabel);

    topRow->addLayout(titleLayout, 1);

    auto* rightCol = new QVBoxLayout();
    rightCol->setSpacing(6);
    rightCol->setAlignment(Qt::AlignRight | Qt::AlignVCenter);

    m_statusLabel = new QLabel(this);
    m_statusLabel->setAlignment(Qt::AlignRight | Qt::AlignVCenter);
    rightCol->addWidget(m_statusLabel);

    auto* btnRow = new QHBoxLayout();
    btnRow->setSpacing(8);
    btnRow->addStretch();

    m_actionBtn = new QPushButton(this);
    m_actionBtn->setCursor(Qt::PointingHandCursor);
    m_actionBtn->setFixedHeight(32);
    m_actionBtn->setIconSize(QSize(14, 14));
    btnRow->addWidget(m_actionBtn);

    m_uninstallBtn = new QPushButton("卸载", this);
    m_uninstallBtn->setCursor(Qt::PointingHandCursor);
    m_uninstallBtn->setFixedHeight(32);
    m_uninstallBtn->setIconSize(QSize(14, 14));
    btnRow->addWidget(m_uninstallBtn);

    rightCol->addLayout(btnRow);
    topRow->addLayout(rightCol, 0);

    cardLayout->addLayout(topRow);

    // 下载/解压进度条
    m_progressBar = new QProgressBar(this);
    m_progressBar->setFixedHeight(6);
    m_progressBar->setTextVisible(false);
    m_progressBar->hide();
    cardLayout->addWidget(m_progressBar);

    connect(m_actionBtn, &QPushButton::clicked, this, [this]() {
        if (m_info.status == PluginStatus::NotInstalled || m_info.status == PluginStatus::Failed) {
            emit installRequested(m_info.id);
        } else if (m_info.status == PluginStatus::Downloading) {
            emit cancelRequested(m_info.id);
        }
    });

    connect(m_uninstallBtn, &QPushButton::clicked, this, [this]() {
        emit uninstallRequested(m_info.id);
    });

    connect(&ThemeManager::instance(), &ThemeManager::themeChanged, this, [this](bool) {
        applyTheme();
    });
}

void PluginCardWidget::refreshCardIcon()
{
    if (!m_iconLabel) return;
    const bool dark = ThemeManager::instance().isDarkMode();
    m_iconLabel->setStyleSheet(
        QString("QLabel#pluginIconBadge { background-color: %1; border: none; border-radius: 12px; }")
            .arg(dark ? "#1A2B48" : "#EBF3FF"));
    m_iconLabel->setPixmap(SvgIconHelper::renderPixmap(
        resolvedIconPath(), QSize(22, 22),
        QColor(dark ? "#7DB4FF" : "#1D66DB"), devicePixelRatioF()));
}

void PluginCardWidget::applyTheme()
{
    const bool dark = ThemeManager::instance().isDarkMode();
    setStyleSheet(
        dark ? QString("QWidget#pluginCard { background-color: #1C1C1E; border: 1px solid #2C2C30; border-radius: 16px; font-family: %1; }"
                       "QWidget#pluginCard:hover { border-color: #48484E; }").arg(kMiuixFont)
             : QString("QWidget#pluginCard { background-color: #FFFFFF; border: 1px solid #EAEAEF; border-radius: 16px; font-family: %1; }"
                       "QWidget#pluginCard:hover { border-color: #D4D4DC; }").arg(kMiuixFont)
    );
    refreshCardIcon();

    if (m_titleLabel) {
        m_titleLabel->setStyleSheet(
            QString("font-size: 14px; font-weight: 700; color: %1;").arg(dark ? "#F2F2F5" : "#1A1A1A"));
    }
    if (m_descLabel) {
        m_descLabel->setStyleSheet(
            QString("font-size: 12px; font-weight: 400; color: %1; line-height: 1.45;").arg(dark ? "#A0A0A8" : "#666666"));
    }
    if (m_categoryBadge) {
        m_categoryBadge->setStyleSheet(dark
            ? "font-size: 11px; color: #7DB4FF; background-color: #1A2B48; padding: 2px 8px; border-radius: 8px; font-weight: 600;"
            : "font-size: 11px; color: #1D66DB; background-color: #EBF3FF; padding: 2px 8px; border-radius: 8px; font-weight: 600;");
    }
    if (m_sizeLabel) {
        m_sizeLabel->setStyleSheet(
            QString("font-size: 11px; font-weight: 400; color: %1;").arg(dark ? "#8E8E98" : "#737373"));
    }
    if (m_uninstallBtn) {
        m_uninstallBtn->setStyleSheet(
            dark ? "QPushButton { background-color: #3A1B1C; color: #F25C58; border: 1px solid #592628; border-radius: 10px; padding: 4px 12px; font-size: 12px; font-weight: 600; }"
                   "QPushButton:hover { background-color: #E53935; border-color: #F25C58; color: #FFFFFF; }"
                 : "QPushButton { background-color: #FDECEC; color: #E53935; border: none; border-radius: 10px; padding: 4px 12px; font-size: 12px; font-weight: 600; }"
                   "QPushButton:hover { background-color: #FBD7D7; }"
        );
        m_uninstallBtn->setIcon(SvgIconHelper::createIcon(
            ":/icons/ui/ui_trash.svg", QSize(14, 14),
            QColor(dark ? "#F25C58" : "#E53935"), devicePixelRatioF()));
    }
    if (m_progressBar) {
        m_progressBar->setStyleSheet(
            dark ? "QProgressBar { background-color: #262629; border: none; border-radius: 3px; }"
                   "QProgressBar::chunk { background-color: #4C91FF; border-radius: 3px; }"
                 : "QProgressBar { background-color: #F0F0F3; border: none; border-radius: 3px; }"
                   "QProgressBar::chunk { background-color: #3482FF; border-radius: 3px; }"
        );
    }

    refreshState();
}

void PluginCardWidget::refreshState()
{
    const bool dark = ThemeManager::instance().isDarkMode();
    const qreal dpr = devicePixelRatioF();

    auto statusStyle = [dark](const char* lightColor, const char* darkColor) {
        return QString("color: %1; font-size: 12px; font-weight: 600;").arg(dark ? darkColor : lightColor);
    };

    const QString primaryBtnStyle = dark
        ? "QPushButton { background-color: #4C91FF; color: #FFFFFF; border: none; border-radius: 10px; padding: 4px 14px; font-size: 12px; font-weight: 600; }"
          "QPushButton:hover { background-color: #3A82F6; }"
          "QPushButton:pressed { background-color: #256CE0; }"
        : "QPushButton { background-color: #3482FF; color: #FFFFFF; border: none; border-radius: 10px; padding: 4px 14px; font-size: 12px; font-weight: 600; }"
          "QPushButton:hover { background-color: #2270F0; }"
          "QPushButton:pressed { background-color: #185ED6; }";

    const QString neutralBtnStyle = dark
        ? "QPushButton { background-color: #262629; color: #F2F2F5; border: 1px solid #48484E; border-radius: 10px; padding: 4px 12px; font-size: 12px; font-weight: 600; }"
          "QPushButton:hover { background-color: #323236; color: #F25C58; border-color: #F25C58; }"
        : "QPushButton { background-color: #F0F0F3; color: #1A1A1A; border: none; border-radius: 10px; padding: 4px 12px; font-size: 12px; font-weight: 600; }"
          "QPushButton:hover { background-color: #FDECEC; color: #E53935; }";

    const QString disabledBtnStyle = dark
        ? "QPushButton { background-color: #262629; color: #8E8E98; border: 1px solid #2C2C30; border-radius: 10px; padding: 4px 12px; font-size: 12px; font-weight: 600; }"
        : "QPushButton { background-color: #F0F0F3; color: #737373; border: none; border-radius: 10px; padding: 4px 12px; font-size: 12px; font-weight: 600; }";

    const QString successBtnStyle = dark
        ? "QPushButton { background-color: #133325; color: #34C782; border: none; border-radius: 10px; padding: 4px 12px; font-size: 12px; font-weight: 600; }"
        : "QPushButton { background-color: #E8F8F0; color: #1AAD6E; border: none; border-radius: 10px; padding: 4px 12px; font-size: 12px; font-weight: 600; }";

    switch (m_info.status) {
    case PluginStatus::NotInstalled:
        m_statusLabel->setText("未安装");
        m_statusLabel->setStyleSheet(statusStyle("#737373", "#8E8E98"));
        m_actionBtn->setText("一键安装");
        m_actionBtn->setIcon(SvgIconHelper::createIcon(
            ":/icons/ui/ui_download.svg", QSize(14, 14), QColor("#FFFFFF"), dpr));
        m_actionBtn->setEnabled(true);
        m_actionBtn->setStyleSheet(primaryBtnStyle);
        m_uninstallBtn->hide();
        m_progressBar->hide();
        break;

    case PluginStatus::Downloading:
        m_statusLabel->setText(m_info.statusMessage.isEmpty() ? "下载中..." : m_info.statusMessage);
        m_statusLabel->setStyleSheet(statusStyle("#1D66DB", "#7DB4FF"));
        m_actionBtn->setText("取消");
        m_actionBtn->setIcon(SvgIconHelper::createIcon(
            ":/icons/ui/ui_stop.svg", QSize(14, 14), QColor(dark ? "#F2F2F5" : "#1A1A1A"), dpr));
        m_actionBtn->setEnabled(true);
        m_actionBtn->setStyleSheet(neutralBtnStyle);
        m_uninstallBtn->hide();
        m_progressBar->show();
        m_progressBar->setValue(m_info.progressPercent);
        break;

    case PluginStatus::Extracting:
        m_statusLabel->setText("解压部署中...");
        m_statusLabel->setStyleSheet(statusStyle("#E88B00", "#F5A623"));
        m_actionBtn->setText("正在部署...");
        m_actionBtn->setIcon(QIcon());
        m_actionBtn->setEnabled(false);
        m_actionBtn->setStyleSheet(disabledBtnStyle);
        m_uninstallBtn->hide();
        m_progressBar->show();
        m_progressBar->setValue(100);
        break;

    case PluginStatus::Installed:
        m_statusLabel->setText("已就绪");
        m_statusLabel->setStyleSheet(statusStyle("#1AAD6E", "#34C782"));
        m_actionBtn->setText("已安装");
        m_actionBtn->setIcon(SvgIconHelper::createIcon(
            ":/icons/ui/ui_check.svg", QSize(14, 14), QColor(dark ? "#34C782" : "#1AAD6E"), dpr));
        m_actionBtn->setEnabled(false);
        m_actionBtn->setStyleSheet(successBtnStyle);
        m_uninstallBtn->show();
        m_progressBar->hide();
        break;

    case PluginStatus::Failed: {
        QString errSummary = "下载失败";
        if (m_info.statusMessage.contains("404") || m_info.statusMessage.contains("Not Found", Qt::CaseInsensitive)) {
            errSummary = "失败 (404 资源未上传)";
        } else if (m_info.statusMessage.contains("timeout", Qt::CaseInsensitive) || m_info.statusMessage.contains("timed out", Qt::CaseInsensitive)) {
            errSummary = "失败 (网络超时)";
        } else if (m_info.statusMessage.contains("Connection refused", Qt::CaseInsensitive) || m_info.statusMessage.contains("Host not found", Qt::CaseInsensitive)) {
            errSummary = "失败 (网络无法连通)";
        }
        m_statusLabel->setText(errSummary);
        m_statusLabel->setToolTip(m_info.statusMessage.isEmpty()
            ? "下载或部署发生错误，请检查网络或检查 GitHub Release 资源是否发布"
            : m_info.statusMessage);
        m_statusLabel->setStyleSheet(statusStyle("#E53935", "#F25C58"));
        m_actionBtn->setText("重试");
        m_actionBtn->setIcon(SvgIconHelper::createIcon(
            ":/icons/ui/ui_update.svg", QSize(14, 14), QColor("#FFFFFF"), dpr));
        m_actionBtn->setEnabled(true);
        m_actionBtn->setStyleSheet(primaryBtnStyle);
        m_uninstallBtn->hide();
        m_progressBar->hide();
        break;
    }
    }
}

void PluginCardWidget::updateInfo(const PluginInfo& info)
{
    m_info = info;
    refreshCardIcon();
    refreshState();
}

void PluginCardWidget::updateProgress(int percent, qint64 downloaded, qint64 total, double speedMBs)
{
    m_info.progressPercent = percent;
    m_info.downloadedBytes = downloaded;
    m_info.totalBytes = total;
    m_info.speedBytesPerSec = speedMBs;

    const double dlMB = downloaded / (1024.0 * 1024.0);
    const double totMB = (total > 0 ? total : m_info.sizeBytes) / (1024.0 * 1024.0);

    m_statusLabel->setText(QString("下载中 %1% (%2/%3 MB · %4 MB/s)")
                           .arg(percent)
                           .arg(dlMB, 0, 'f', 1)
                           .arg(totMB, 0, 'f', 1)
                           .arg(speedMBs, 0, 'f', 1));
    m_progressBar->show();
    m_progressBar->setValue(percent);
}

// -------------------------------------------------------------
// PluginMarketDialog: 插件中心主窗口
// -------------------------------------------------------------
void PluginMarketDialog::showSingleton()
{
    static QPointer<PluginMarketDialog> s_instance;
    if (!s_instance) {
        s_instance = new PluginMarketDialog();
        s_instance->setAttribute(Qt::WA_DeleteOnClose, false);
    }
    s_instance->show();
    s_instance->raise();
    s_instance->activateWindow();
}

PluginMarketDialog::PluginMarketDialog(QWidget* parent)
    : QDialog(parent)
{
    setWindowTitle("Scrshot 扩展插件中心");
    resize(860, 620);
    setMinimumSize(760, 520);
    setWindowFlags(Qt::Window | Qt::WindowCloseButtonHint | Qt::WindowTitleHint | Qt::WindowMinMaxButtonsHint);

    // 同步 Windows 原生标题栏深色样式
    ThemeManager::installDarkTitleBar(this);

    setupUi();

    // 监听 PluginManager 信号
    connect(&PluginManager::instance(), &PluginManager::pluginsRefreshed, this, &PluginMarketDialog::renderPluginList);

    connect(&PluginManager::instance(), &PluginManager::pluginStatusChanged, this, [this](const QString& id, PluginStatus, const QString&) {
        if (m_cardMap.contains(id)) {
            m_cardMap[id]->updateInfo(PluginManager::instance().pluginInfo(id));
        }
    });

    connect(&PluginManager::instance(), &PluginManager::pluginProgressChanged, this, [this](const QString& id, int percent, qint64 downloaded, qint64 total, double speedMBs) {
        if (m_cardMap.contains(id)) {
            m_cardMap[id]->updateProgress(percent, downloaded, total, speedMBs);
        }
    });

    PluginManager::instance().refreshAllStatus();
}

void PluginMarketDialog::setupUi()
{
    auto* mainLayout = new QVBoxLayout(this);
    mainLayout->setContentsMargins(20, 18, 20, 16);
    mainLayout->setSpacing(12);

    // 顶部操作栏
    auto* topMenuLayout = new QHBoxLayout();
    topMenuLayout->setSpacing(10);

    auto* titleLabel = new QLabel("插件中心", this);
    titleLabel->setObjectName("marketTitle");
    topMenuLayout->addWidget(titleLabel);

    m_refreshBtn = new QPushButton("刷新", this);
    m_refreshBtn->setCursor(Qt::PointingHandCursor);
    m_refreshBtn->setIconSize(QSize(15, 15));
    m_refreshBtn->setToolTip("重新检查本地与云端扩展组件状态");
    connect(m_refreshBtn, &QPushButton::clicked, this, []() {
        PluginManager::instance().refreshAllStatus();
    });
    topMenuLayout->addWidget(m_refreshBtn);

    m_installZipBtn = new QPushButton("本地导入 ZIP", this);
    m_installZipBtn->setObjectName("marketPrimaryBtn");
    m_installZipBtn->setCursor(Qt::PointingHandCursor);
    m_installZipBtn->setIconSize(QSize(15, 15));
    m_installZipBtn->setToolTip("从本地选择下载好的离线扩展压缩包 (.zip) 一键自动导入部署");
    connect(m_installZipBtn, &QPushButton::clicked, this, [this]() {
        const QString zipPath = QFileDialog::getOpenFileName(
            this,
            "选择离线插件扩展包 (.zip)",
            "",
            "扩展包 (*.zip);;所有文件 (*.*)"
        );
        if (!zipPath.isEmpty()) {
            PluginManager::instance().installFromLocalZip(zipPath);
        }
    });
    topMenuLayout->addWidget(m_installZipBtn);

    m_openDirBtn = new QPushButton("插件目录", this);
    m_openDirBtn->setCursor(Qt::PointingHandCursor);
    m_openDirBtn->setIconSize(QSize(15, 15));
    m_openDirBtn->setToolTip("在资源管理器中查看本地 plugins/ 插件安装目录");
    connect(m_openDirBtn, &QPushButton::clicked, this, [this]() {
        const QString dir = PluginManager::instance().pluginRootDir();
        QDir().mkpath(dir);
        QDesktopServices::openUrl(QUrl::fromLocalFile(dir));
    });
    topMenuLayout->addWidget(m_openDirBtn);

    topMenuLayout->addStretch();

    m_searchEdit = new QLineEdit(this);
    m_searchEdit->setPlaceholderText("搜索插件名称、描述或分类...");
    m_searchEdit->setClearButtonEnabled(true);
    m_searchEdit->setFixedWidth(230);
    connect(m_searchEdit, &QLineEdit::textChanged, this, &PluginMarketDialog::filterPlugins);
    topMenuLayout->addWidget(m_searchEdit);

    mainLayout->addLayout(topMenuLayout);

    auto* ribbonSeparator = new QFrame(this);
    ribbonSeparator->setObjectName("marketSeparator");
    ribbonSeparator->setFrameShape(QFrame::HLine);
    mainLayout->addWidget(ribbonSeparator);

    // 分类胶囊标签栏 (全部 / OCR / 翻译 / 公式 / 录屏 / 已安装)
    auto* filterLayout = new QHBoxLayout();
    filterLayout->setSpacing(8);

    auto addFilter = [this, filterLayout](QPushButton*& btnOut, const QString& label, const QString& categoryKey) {
        btnOut = new QPushButton(label, this);
        btnOut->setCursor(Qt::PointingHandCursor);
        btnOut->setFixedHeight(30);
        connect(btnOut, &QPushButton::clicked, this, [this, categoryKey]() {
            m_currentCategory = categoryKey;
            updateCategoryButtons();
            filterPlugins();
        });
        filterLayout->addWidget(btnOut);
    };

    addFilter(m_filterAllBtn, "全部", "All");
    addFilter(m_filterOcrBtn, "OCR", "文字识别");
    addFilter(m_filterTransBtn, "翻译", "离线翻译");
    addFilter(m_filterFormulaBtn, "公式", "公式识别");
    addFilter(m_filterRecorderBtn, "录屏", "录屏扩展");
    addFilter(m_filterInstalledBtn, "已安装", "Installed");
    filterLayout->addStretch();

    mainLayout->addLayout(filterLayout);

    // 插件卡片列表滚动区
    m_scrollArea = new QScrollArea(this);
    m_scrollArea->setWidgetResizable(true);
    m_scrollArea->setFrameShape(QFrame::NoFrame);

    m_cardsContainer = new QWidget();
    m_cardsContainer->setStyleSheet("background-color: transparent;");
    m_cardsLayout = new QVBoxLayout(m_cardsContainer);
    m_cardsLayout->setContentsMargins(0, 4, 8, 4);
    m_cardsLayout->setSpacing(10);

    m_scrollArea->setWidget(m_cardsContainer);
    mainLayout->addWidget(m_scrollArea, 1);

    // 底部提示栏
    auto* bottomLayout = new QHBoxLayout();
    bottomLayout->setSpacing(8);

    m_hintIconLbl = new QLabel(this);
    m_hintIconLbl->setFixedSize(14, 14);
    m_hintIconLbl->setAlignment(Qt::AlignCenter);
    bottomLayout->addWidget(m_hintIconLbl, 0, Qt::AlignVCenter);

    auto* hintLabel = new QLabel("提示：扩展包下载或导入后将自动解压热加载，无需重启软件", this);
    hintLabel->setObjectName("marketHint");
    bottomLayout->addWidget(hintLabel, 0, Qt::AlignVCenter);

    bottomLayout->addStretch();

    auto* closeBtn = new QPushButton("关闭", this);
    closeBtn->setCursor(Qt::PointingHandCursor);
    connect(closeBtn, &QPushButton::clicked, this, &QDialog::accept);
    bottomLayout->addWidget(closeBtn);

    mainLayout->addLayout(bottomLayout);

    applyTheme();
    connect(&ThemeManager::instance(), &ThemeManager::themeChanged, this, [this](bool) {
        applyTheme();
    });

    renderPluginList();
}

void PluginMarketDialog::updateCategoryButtons()
{
    const bool dark = ThemeManager::instance().isDarkMode();

    auto stylePill = [dark](QPushButton* btn, bool active) {
        if (!btn) return;
        if (active) {
            btn->setStyleSheet(dark
                ? "QPushButton { background-color: #1A2B48; color: #7DB4FF; border: none; border-radius: 15px; padding: 4px 14px; font-size: 12px; font-weight: 600; }"
                : "QPushButton { background-color: #EBF3FF; color: #1D66DB; border: none; border-radius: 15px; padding: 4px 14px; font-size: 12px; font-weight: 600; }");
        } else {
            btn->setStyleSheet(dark
                ? "QPushButton { background-color: #262629; color: #A0A0A8; border: 1px solid #2C2C30; border-radius: 15px; padding: 4px 14px; font-size: 12px; font-weight: 400; }"
                  "QPushButton:hover { background-color: #323236; color: #F2F2F5; }"
                : "QPushButton { background-color: #F0F0F3; color: #666666; border: none; border-radius: 15px; padding: 4px 14px; font-size: 12px; font-weight: 400; }"
                  "QPushButton:hover { background-color: #E5E5EA; color: #1A1A1A; }");
        }
    };

    stylePill(m_filterAllBtn, m_currentCategory == "All");
    stylePill(m_filterOcrBtn, m_currentCategory == "文字识别");
    stylePill(m_filterTransBtn, m_currentCategory == "离线翻译");
    stylePill(m_filterFormulaBtn, m_currentCategory == "公式识别");
    stylePill(m_filterRecorderBtn, m_currentCategory == "录屏扩展");
    stylePill(m_filterInstalledBtn, m_currentCategory == "Installed");
}

void PluginMarketDialog::applyTheme()
{
    const bool dark = ThemeManager::instance().isDarkMode();
    const qreal dpr = devicePixelRatioF();

    setStyleSheet(ThemeManager::instance().getPluginMarketStyle());

    auto* separator = findChild<QFrame*>("marketSeparator");
    if (separator) {
        separator->setStyleSheet(dark
            ? "QFrame#marketSeparator { background-color: #2C2C30; max-height: 1px; border: none; }"
            : "QFrame#marketSeparator { background-color: #EBEBEF; max-height: 1px; border: none; }");
    }
    if (m_scrollArea && m_scrollArea->viewport()) {
        m_scrollArea->viewport()->setStyleSheet("background: transparent;");
    }

    const QColor normalFg(dark ? "#F2F2F5" : "#1A1A1A");
    if (m_refreshBtn) {
        m_refreshBtn->setIcon(SvgIconHelper::createIcon(":/icons/ui/ui_update.svg", QSize(15, 15), normalFg, dpr));
    }
    if (m_installZipBtn) {
        m_installZipBtn->setIcon(SvgIconHelper::createIcon(":/icons/ui/ui_download.svg", QSize(15, 15), QColor("#FFFFFF"), dpr));
    }
    if (m_openDirBtn) {
        m_openDirBtn->setIcon(SvgIconHelper::createIcon(":/icons/ui/ui_folder.svg", QSize(15, 15), normalFg, dpr));
    }
    if (m_hintIconLbl) {
        m_hintIconLbl->setPixmap(SvgIconHelper::renderPixmap(
            ":/icons/ui/ui_tip.svg", QSize(14, 14), QColor(dark ? "#8E8E98" : "#737373"), dpr));
    }

    updateCategoryButtons();
}

void PluginMarketDialog::renderPluginList()
{
    m_cardMap.clear();
    QLayoutItem* item;
    while ((item = m_cardsLayout->takeAt(0)) != nullptr) {
        if (item->widget()) {
            delete item->widget();
        }
        delete item;
    }

    const auto& list = PluginManager::instance().plugins();
    for (const auto& p : list) {
        auto* card = new PluginCardWidget(p, m_cardsContainer);
        connect(card, &PluginCardWidget::installRequested, this, [](const QString& id) {
            PluginManager::instance().installPlugin(id);
        });
        connect(card, &PluginCardWidget::cancelRequested, this, [](const QString& id) {
            PluginManager::instance().cancelDownload(id);
        });
        connect(card, &PluginCardWidget::uninstallRequested, this, [this](const QString& id) {
            auto reply = QMessageBox::question(
                this,
                "确认卸载插件",
                "确定要卸载该扩展插件吗？卸载后将自动删除本地模型文件并释放磁盘空间。",
                QMessageBox::Yes | QMessageBox::No,
                QMessageBox::No
            );
            if (reply == QMessageBox::Yes) {
                PluginManager::instance().uninstallPlugin(id);
            }
        });

        m_cardsLayout->addWidget(card);
        m_cardMap[p.id] = card;
    }

    m_emptyStateLabel = new QLabel(QStringLiteral("没有找到匹配的插件\n试试其他关键词，或切换分类查看。"), m_cardsContainer);
    m_emptyStateLabel->setAlignment(Qt::AlignCenter);
    m_emptyStateLabel->setWordWrap(true);
    m_emptyStateLabel->setMinimumHeight(120);
    m_emptyStateLabel->hide();
    m_cardsLayout->addWidget(m_emptyStateLabel);

    m_cardsLayout->addStretch();
    filterPlugins();
}

void PluginMarketDialog::filterPlugins()
{
    const QString query = m_searchEdit ? m_searchEdit->text().trimmed().toLower() : "";
    const auto& list = PluginManager::instance().plugins();
    int visibleCount = 0;

    for (const auto& p : list) {
        if (!m_cardMap.contains(p.id)) continue;
        auto* card = m_cardMap[p.id];

        bool matchCategory = true;
        if (m_currentCategory == "Installed") {
            matchCategory = (p.status == PluginStatus::Installed);
        } else if (m_currentCategory != "All") {
            matchCategory = (p.category == m_currentCategory);
        }

        bool matchQuery = true;
        if (!query.isEmpty()) {
            matchQuery = p.name.toLower().contains(query) ||
                         p.description.toLower().contains(query) ||
                         p.category.toLower().contains(query);
        }

        const bool visible = matchCategory && matchQuery;
        card->setVisible(visible);
        if (visible) ++visibleCount;
    }
    if (m_emptyStateLabel) m_emptyStateLabel->setVisible(visibleCount == 0);
}
