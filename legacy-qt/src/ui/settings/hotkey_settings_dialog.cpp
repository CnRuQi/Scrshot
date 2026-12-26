#include "hotkey_settings_dialog.h"
#include "../../core/app_settings.h"
#include "../../core/startup_manager.h"
#include "../../core/theme_manager.h"
#include "../../core/formula/formula_ocr_manager.h"
#include "../../core/network/network_proxy_manager.h"
#include "../../core/save_path_manager.h"
#include "../../core/update/update_manager.h"
#include "../common/svg_icon_helper.h"
#include "../update/update_dialog.h"
#include "../wheel_guard.h"
#include <QSettings>
#include <QMessageBox>
#include <QScrollArea>
#include <QListView>
#include <QFileDialog>
#include <QDir>
#include <QPointer>
#include <QCoreApplication>
#include <memory>

HotkeySettingsDialog::HotkeySettingsDialog(QWidget* parent)
    : QDialog(parent)
{
    setWindowFlags(Qt::Dialog | Qt::WindowCloseButtonHint | Qt::WindowTitleHint);
    setWindowTitle("设置 - Scrshot");
    setMinimumSize(560, 520);
    resize(620, 650);

    // 同步 Windows 原生标题栏深色样式
    ThemeManager::installDarkTitleBar(this);

    setupUi();
    loadFromConfig();
}

void HotkeySettingsDialog::setupUi()
{
    auto* mainLayout = new QVBoxLayout(this);
    mainLayout->setContentsMargins(18, 16, 18, 16);
    mainLayout->setSpacing(12);

    auto* headerLayout = new QHBoxLayout();
    headerLayout->setContentsMargins(4, 2, 4, 4);
    headerLayout->setSpacing(12);

    auto* headerBadge = createIconBadge(this, ":/icons/ui/ui_settings.svg", true);
    headerLayout->addWidget(headerBadge, 0, Qt::AlignVCenter);

    auto* titleVBox = new QVBoxLayout();
    titleVBox->setSpacing(3);

    auto* titleLabel = new QLabel("系统与偏好设置", this);
    titleLabel->setObjectName("dialogHeaderTitle");
    titleVBox->addWidget(titleLabel);

    auto* subTitleLabel = new QLabel("配置系统启动偏好、文字标注习惯、网络代理与版本更新", this);
    subTitleLabel->setObjectName("dialogHeaderSubtitle");
    titleVBox->addWidget(subTitleLabel);

    headerLayout->addLayout(titleVBox, 1);
    mainLayout->addLayout(headerLayout);

    m_tabWidget = new QTabWidget(this);
    m_tabWidget->addTab(createGeneralTab(), "常规设置");
    m_tabWidget->addTab(createHotkeysTab(), "快捷键设置");
    mainLayout->addWidget(m_tabWidget, 1);

    auto* btnLayout = new QHBoxLayout();
    btnLayout->setSpacing(10);

    m_resetBtn = new QPushButton("恢复默认设置", this);
    m_resetBtn->setObjectName("resetBtn");
    m_resetBtn->setCursor(Qt::PointingHandCursor);
    connect(m_resetBtn, &QPushButton::clicked, this, &HotkeySettingsDialog::resetAllDefaults);
    btnLayout->addWidget(m_resetBtn);

    btnLayout->addStretch();

    m_cancelBtn = new QPushButton("取消", this);
    m_cancelBtn->setObjectName("cancelBtn");
    m_cancelBtn->setCursor(Qt::PointingHandCursor);
    connect(m_cancelBtn, &QPushButton::clicked, this, &QDialog::reject);
    btnLayout->addWidget(m_cancelBtn);

    m_saveBtn = new QPushButton("保存并应用", this);
    m_saveBtn->setObjectName("saveBtn");
    m_saveBtn->setCursor(Qt::PointingHandCursor);
    m_saveBtn->setDefault(true);
    connect(m_saveBtn, &QPushButton::clicked, this, [this]() {
        if (saveToConfig()) {
            accept();
        }
    });
    btnLayout->addWidget(m_saveBtn);

    mainLayout->addLayout(btnLayout);

    applyTheme();
    connect(&ThemeManager::instance(), &ThemeManager::themeChanged, this, [this](bool) {
        applyTheme();
    });
}

void HotkeySettingsDialog::applyTheme()
{
    const bool dark = ThemeManager::instance().isDarkMode();
    setStyleSheet(ThemeManager::instance().getSettingsDialogStyle());

    for (const auto& refresher : m_themeRefreshers) {
        if (refresher) {
            refresher(dark);
        }
    }
    refreshProxyTestResultStyle();
}

void HotkeySettingsDialog::refreshProxyTestResultStyle()
{
    if (!m_testProxyResultLbl || !m_testProxyIconLbl) return;

    const bool dark = ThemeManager::instance().isDarkMode();
    const qreal dpr = devicePixelRatioF();

    switch (m_testProxyState) {
    case ProxyTestState::Idle:
        m_testProxyIconLbl->hide();
        m_testProxyResultLbl->setStyleSheet(
            QString("color: %1; font-size: 12px; font-weight: 400;")
                .arg(dark ? "#8E8E98" : "#737373"));
        break;
    case ProxyTestState::Testing:
        m_testProxyIconLbl->hide();
        m_testProxyResultLbl->setStyleSheet(
            QString("color: %1; font-size: 12px; font-weight: 600;")
                .arg(dark ? "#7DB4FF" : "#1D66DB"));
        break;
    case ProxyTestState::Success:
        m_testProxyIconLbl->setPixmap(SvgIconHelper::renderPixmap(
            ":/icons/ui/ui_check.svg", QSize(14, 14),
            QColor(dark ? "#34C782" : "#1AAD6E"), dpr));
        m_testProxyIconLbl->show();
        m_testProxyResultLbl->setStyleSheet(
            QString("color: %1; font-size: 12px; font-weight: 600;")
                .arg(dark ? "#34C782" : "#1AAD6E"));
        break;
    case ProxyTestState::Failed:
        m_testProxyIconLbl->setPixmap(SvgIconHelper::renderPixmap(
            ":/icons/toolbar/tool_cancel.svg", QSize(14, 14),
            QColor(dark ? "#F25C58" : "#E53935"), dpr));
        m_testProxyIconLbl->show();
        m_testProxyResultLbl->setStyleSheet(
            QString("color: %1; font-size: 12px; font-weight: 600;")
                .arg(dark ? "#F25C58" : "#E53935"));
        break;
    }
}

QLabel* HotkeySettingsDialog::createIconBadge(QWidget* parent, const QString& svgPath, bool accentTint)
{
    auto* iconBadge = new QLabel(parent);
    iconBadge->setObjectName("settingIconBadge");
    iconBadge->setFixedSize(36, 36);
    iconBadge->setAlignment(Qt::AlignCenter);
    iconBadge->setAttribute(Qt::WA_StyledBackground, true);

    QPointer<QLabel> badgeGuard(iconBadge);
    QPointer<HotkeySettingsDialog> selfGuard(this);
    m_themeRefreshers.append([badgeGuard, selfGuard, svgPath, accentTint](bool dark) {
        if (!badgeGuard || !selfGuard) return;
        const QString bg = accentTint ? (dark ? "#1A2B48" : "#EBF3FF")
                                      : (dark ? "#262629" : "#F0F0F3");
        const QColor fg(accentTint ? (dark ? "#7DB4FF" : "#1D66DB")
                                   : (dark ? "#F2F2F5" : "#1A1A1A"));
        badgeGuard->setStyleSheet(
            QString("QLabel#settingIconBadge { background-color: %1; border: none; border-radius: 10px; "
                    "min-width: 36px; max-width: 36px; min-height: 36px; max-height: 36px; }")
                .arg(bg));
        badgeGuard->setPixmap(SvgIconHelper::renderPixmap(
            svgPath, QSize(18, 18), fg, selfGuard->devicePixelRatioF()));
    });

    return iconBadge;
}

QWidget* HotkeySettingsDialog::createSectionHeader(QWidget* parent, const QString& svgPath, const QString& title)
{
    auto* header = new QWidget(parent);
    auto* hLayout = new QHBoxLayout(header);
    hLayout->setContentsMargins(0, 0, 0, 2);
    hLayout->setSpacing(8);

    auto* iconLbl = new QLabel(header);
    iconLbl->setFixedSize(16, 16);
    iconLbl->setAlignment(Qt::AlignCenter);
    hLayout->addWidget(iconLbl, 0, Qt::AlignVCenter);

    auto* lbl = new QLabel(title, header);
    lbl->setObjectName("cardTitle");
    hLayout->addWidget(lbl, 1, Qt::AlignVCenter);

    QPointer<QLabel> iconGuard(iconLbl);
    QPointer<HotkeySettingsDialog> selfGuard(this);
    m_themeRefreshers.append([iconGuard, selfGuard, svgPath](bool dark) {
        if (!iconGuard || !selfGuard) return;
        iconGuard->setPixmap(SvgIconHelper::renderPixmap(
            svgPath, QSize(16, 16),
            QColor(dark ? "#7DB4FF" : "#1D66DB"), selfGuard->devicePixelRatioF()));
    });

    return header;
}

QWidget* HotkeySettingsDialog::createKeyRow(const QString& title, const QString& desc, QKeySequenceEdit*& editOut)
{
    auto* rowWidget = new QWidget(this);
    auto* rowLayout = new QHBoxLayout(rowWidget);
    rowLayout->setContentsMargins(4, 3, 4, 3);
    rowLayout->setSpacing(12);

    auto* labelLayout = new QVBoxLayout();
    labelLayout->setSpacing(1);
    auto* titleLbl = new QLabel(title, rowWidget);
    titleLbl->setObjectName("settingRowTitle");
    labelLayout->addWidget(titleLbl);

    if (!desc.isEmpty()) {
        auto* descLbl = new QLabel(desc, rowWidget);
        descLbl->setObjectName("rowDesc");
        labelLayout->addWidget(descLbl);
    }
    rowLayout->addLayout(labelLayout, 1);

    editOut = new QKeySequenceEdit(rowWidget);
    editOut->setFixedWidth(140);
    rowLayout->addWidget(editOut);

    auto* clearBtn = new QPushButton(rowWidget);
    clearBtn->setObjectName("clearBtn");
    clearBtn->setToolTip("清空此快捷键");
    clearBtn->setFixedSize(28, 28);
    clearBtn->setIconSize(QSize(14, 14));
    clearBtn->setCursor(Qt::PointingHandCursor);
    connect(clearBtn, &QPushButton::clicked, editOut, &QKeySequenceEdit::clear);
    rowLayout->addWidget(clearBtn);

    QPointer<QPushButton> clearGuard(clearBtn);
    QPointer<HotkeySettingsDialog> selfGuard(this);
    m_themeRefreshers.append([clearGuard, selfGuard](bool dark) {
        if (!clearGuard || !selfGuard) return;
        clearGuard->setIcon(SvgIconHelper::createIcon(
            ":/icons/toolbar/tool_cancel.svg", QSize(14, 14),
            QColor(dark ? "#8E8E98" : "#737373"), selfGuard->devicePixelRatioF()));
    });

    return rowWidget;
}

QWidget* HotkeySettingsDialog::createGeneralTab()
{
    auto* scroll = new QScrollArea();
    scroll->setWidgetResizable(true);
    scroll->setFrameShape(QFrame::NoFrame);

    auto* contentWidget = new QWidget();
    contentWidget->setObjectName("settingsContentWidget");
    auto* layout = new QVBoxLayout(contentWidget);
    layout->setContentsMargins(14, 12, 14, 12);
    layout->setSpacing(12);

    auto makeCard = [](QWidget* parent) -> QFrame* {
        auto* card = new QFrame(parent);
        card->setObjectName("settingsCard");
        card->setFrameShape(QFrame::StyledPanel);
        card->setAttribute(Qt::WA_StyledBackground, true);
        return card;
    };

    auto createSettingRow = [this, makeCard](QWidget* parent, const QString& svgPath, bool accentTint,
                                             const QString& title, const QString& desc,
                                             QWidget* controlWidget = nullptr) -> QFrame* {
        auto* card = makeCard(parent);
        auto* rowLayout = new QHBoxLayout(card);
        rowLayout->setContentsMargins(14, 12, 14, 12);
        rowLayout->setSpacing(14);

        auto* iconBadge = createIconBadge(card, svgPath, accentTint);
        rowLayout->addWidget(iconBadge, 0, Qt::AlignVCenter);

        auto* textLayout = new QVBoxLayout();
        textLayout->setSpacing(2);

        auto* titleLbl = new QLabel(title, card);
        titleLbl->setObjectName("settingRowTitle");
        textLayout->addWidget(titleLbl);

        if (!desc.isEmpty()) {
            auto* descLbl = new QLabel(desc, card);
            descLbl->setObjectName("rowDesc");
            descLbl->setWordWrap(true);
            textLayout->addWidget(descLbl);
        }
        rowLayout->addLayout(textLayout, 1);

        if (controlWidget) {
            rowLayout->addWidget(controlWidget, 0, Qt::AlignVCenter);
        }

        return card;
    };

    // ==========================================
    // 1. 系统启动偏好设置卡片
    // ==========================================
    auto* startupCard = makeCard(contentWidget);
    auto* startupLayout = new QVBoxLayout(startupCard);
    startupLayout->setContentsMargins(14, 12, 14, 12);
    startupLayout->setSpacing(8);

    auto* startupHeader = new QHBoxLayout();
    startupHeader->setSpacing(14);

    auto* startupBadge = createIconBadge(startupCard, ":/icons/ui/ui_startup.svg", true);
    startupHeader->addWidget(startupBadge, 0, Qt::AlignVCenter);

    auto* startupTitleLayout = new QVBoxLayout();
    startupTitleLayout->setSpacing(2);
    auto* startupTitle = new QLabel("系统启动偏好", startupCard);
    startupTitle->setObjectName("settingRowTitle");
    startupTitleLayout->addWidget(startupTitle);
    auto* startupDesc = new QLabel("配置随 Windows 自动运行及启动时静默驻留系统托盘", startupCard);
    startupDesc->setObjectName("rowDesc");
    startupDesc->setWordWrap(true);
    startupTitleLayout->addWidget(startupDesc);
    startupHeader->addLayout(startupTitleLayout, 1);
    startupLayout->addLayout(startupHeader);

    auto* startupChecksLayout = new QVBoxLayout();
    startupChecksLayout->setContentsMargins(50, 0, 0, 0);
    startupChecksLayout->setSpacing(6);

    m_autoStartCheck = new QCheckBox("开机自动启动（随 Windows 登录后台启动 Scrshot）", startupCard);
    m_autoStartCheck->setToolTip("开启后将在当前用户开机启动项注册 Scrshot，随 Windows 登录自动在后台运行");
    startupChecksLayout->addWidget(m_autoStartCheck);

    m_silentStartCheck = new QCheckBox("静默启动（启动后静默驻留托盘，不弹出启动气泡提示）", startupCard);
    m_silentStartCheck->setToolTip("开启后启动时仅静默驻留系统托盘，不弹出启动通知气泡");
    startupChecksLayout->addWidget(m_silentStartCheck);

    startupLayout->addLayout(startupChecksLayout);
    layout->addWidget(startupCard);

    // ==========================================
    // 2. 主题外观设置行
    // ==========================================
    m_themeCombo = new QComboBox();
    m_themeCombo->setView(new QListView(m_themeCombo));
    installWheelGuard(m_themeCombo);
    m_themeCombo->setFixedWidth(215);
    m_themeCombo->addItem("跟随 Windows 系统设置", "Auto");
    m_themeCombo->addItem("明亮浅色模式 (Light)", "Light");
    m_themeCombo->addItem("沉浸深色模式 (Dark)", "Dark");
    layout->addWidget(createSettingRow(contentWidget, ":/icons/ui/ui_theme.svg", true,
        "主题外观风格", "自适应感知 Windows 深色/浅色配色方案，工具栏、托盘与设置统一 Miuix 风格", m_themeCombo));

    // ==========================================
    // 3. 截屏辅助与智能吸附行
    // ==========================================
    m_enableSmartSnappingCheck = new QCheckBox("启用吸附");
    m_enableSmartSnappingCheck->setToolTip("开启后鼠标在屏幕上移动时会自动识别窗口与控件轮廓，可按 Tab 切换候选框；关闭后完全自由拖拽框选。");
    layout->addWidget(createSettingRow(contentWidget, ":/icons/ui/ui_snap.svg", false,
        "窗口与元素智能吸附", "鼠标在屏幕上移动时自动吸附窗口与控件轮廓，按 Tab 循环切换候选选区", m_enableSmartSnappingCheck));

    // ==========================================
    // 4. 文字标注换行与回车确认行
    // ==========================================
    m_textCommitModeCombo = new QComboBox();
    m_textCommitModeCombo->setView(new QListView(m_textCommitModeCombo));
    installWheelGuard(m_textCommitModeCombo);
    m_textCommitModeCombo->setFixedWidth(255);
    m_textCommitModeCombo->addItem("Enter 提交 / Shift+Enter 换行", 0);
    m_textCommitModeCombo->addItem("Ctrl+Enter 提交 / Enter 换行", 1);
    layout->addWidget(createSettingRow(contentWidget, ":/icons/ui/ui_keyboard.svg", false,
        "文字标注换行提交方式", "就地输入支持多行排版，可在此根据个人输入习惯自选换行与提交规则", m_textCommitModeCombo));

    // ==========================================
    // 5. 数学公式识别云端授权行
    // ==========================================
    m_simpleTexTokenEdit = new QLineEdit();
    m_simpleTexTokenEdit->setFixedWidth(230);
    m_simpleTexTokenEdit->setPlaceholderText("填入 Token (可选)");
    m_simpleTexTokenEdit->setEchoMode(QLineEdit::PasswordEchoOnEdit);
    layout->addWidget(createSettingRow(contentWidget, ":/icons/toolbar/tool_formula.svg", true,
        "SimpleTeX 云端公式授权", "前往 simpletex.cn 免费获取，未填时自动无缝降级使用本地离线公式识别插件", m_simpleTexTokenEdit));

    // ==========================================
    // 6. 自定义保存路径 + 自动记忆上次位置
    // ==========================================
    auto* savePathCard = makeCard(contentWidget);
    auto* savePathCardLayout = new QVBoxLayout(savePathCard);
    savePathCardLayout->setContentsMargins(14, 12, 14, 12);
    savePathCardLayout->setSpacing(8);

    auto* savePathHeader = new QHBoxLayout();
    savePathHeader->setSpacing(14);

    auto* saveBadge = createIconBadge(savePathCard, ":/icons/ui/ui_folder.svg", false);
    savePathHeader->addWidget(saveBadge, 0, Qt::AlignVCenter);

    auto* saveTitleLayout = new QVBoxLayout();
    saveTitleLayout->setSpacing(2);
    auto* saveTitle = new QLabel("自定义保存文件路径", savePathCard);
    saveTitle->setObjectName("settingRowTitle");
    saveTitleLayout->addWidget(saveTitle);
    auto* saveDesc = new QLabel("指定固定的截图保存目录。设置后截图 / 长截图 / GIF 录制 / 贴图将直接保存到该目录，不再弹出保存对话框；留空则使用系统图片目录并按需询问", savePathCard);
    saveDesc->setObjectName("rowDesc");
    saveDesc->setWordWrap(true);
    saveTitleLayout->addWidget(saveDesc);
    savePathHeader->addLayout(saveTitleLayout, 1);
    savePathCardLayout->addLayout(savePathHeader);

    auto* savePathLayout = new QHBoxLayout();
    savePathLayout->setSpacing(8);

    m_saveDirEdit = new QLineEdit(savePathCard);
    m_saveDirEdit->setPlaceholderText("默认：系统图片目录（保存时询问）");
    m_saveDirEdit->setReadOnly(true);
    m_saveDirEdit->setToolTip("留空表示使用系统默认图片目录；填写后保存将直接落到该目录");
    savePathLayout->addWidget(m_saveDirEdit, 1);

    auto* browseDirBtn = new QPushButton("浏览…", savePathCard);
    browseDirBtn->setObjectName("cardActionBtn");
    browseDirBtn->setCursor(Qt::PointingHandCursor);
    browseDirBtn->setFixedSize(76, 32);
    savePathLayout->addWidget(browseDirBtn);

    auto* clearDirBtn = new QPushButton("清除", savePathCard);
    clearDirBtn->setObjectName("cardActionBtn");
    clearDirBtn->setCursor(Qt::PointingHandCursor);
    clearDirBtn->setFixedSize(64, 32);
    savePathLayout->addWidget(clearDirBtn);

    savePathCardLayout->addLayout(savePathLayout);

    // 自动记忆上次保存位置
    m_rememberSavePathCheck = new QCheckBox("自动记忆上次保存位置", savePathCard);
    m_rememberSavePathCheck->setToolTip("自动记忆最近一次成功保存的目录，下次打开保存对话框直接定位");
    savePathCardLayout->addWidget(m_rememberSavePathCheck);

    connect(browseDirBtn, &QPushButton::clicked, this, [this]() {
        QString current = m_saveDirEdit->text().trimmed();
        QString dir = QFileDialog::getExistingDirectory(this, "选择截图保存目录",
                                                        current.isEmpty() ? QDir::homePath() : current);
        if (!dir.isEmpty()) {
            m_saveDirEdit->setText(QDir::toNativeSeparators(dir));
        }
    });

    connect(clearDirBtn, &QPushButton::clicked, this, [this]() {
        m_saveDirEdit->clear();
        updateSavePathUiState();
    });

    connect(m_saveDirEdit, &QLineEdit::textChanged, this, [this]() {
        updateSavePathUiState();
    });

    layout->addWidget(savePathCard);

    // ==========================================
    // 7. 网络代理设置卡片 (自定义代理下载)
    // ==========================================
    auto* proxyCard = makeCard(contentWidget);
    auto* proxyLayout = new QVBoxLayout(proxyCard);
    proxyLayout->setContentsMargins(14, 12, 14, 12);
    proxyLayout->setSpacing(10);

    auto* pHeaderRow = new QHBoxLayout();
    pHeaderRow->setSpacing(14);

    auto* proxyBadge = createIconBadge(proxyCard, ":/icons/ui/ui_globe.svg", true);
    pHeaderRow->addWidget(proxyBadge, 0, Qt::AlignVCenter);

    auto* pTitleLayout = new QVBoxLayout();
    pTitleLayout->setSpacing(2);
    auto* pTitleLbl = new QLabel("全局网络代理设置", proxyCard);
    pTitleLbl->setObjectName("settingRowTitle");
    pTitleLayout->addWidget(pTitleLbl);
    auto* pDescLbl = new QLabel("统一覆盖插件中心扩展安装与公式云端识别通道", proxyCard);
    pDescLbl->setObjectName("rowDesc");
    pDescLbl->setWordWrap(true);
    pTitleLayout->addWidget(pDescLbl);
    pHeaderRow->addLayout(pTitleLayout, 1);

    m_proxyTypeCombo = new QComboBox(proxyCard);
    m_proxyTypeCombo->setView(new QListView(m_proxyTypeCombo));
    installWheelGuard(m_proxyTypeCombo);
    m_proxyTypeCombo->setFixedWidth(215);
    m_proxyTypeCombo->addItem("跟随系统代理 (默认)", static_cast<int>(ProxyType::System));
    m_proxyTypeCombo->addItem("自定义代理服务器", static_cast<int>(ProxyType::Custom));
    m_proxyTypeCombo->addItem("直连 (不使用代理)", static_cast<int>(ProxyType::Direct));
    pHeaderRow->addWidget(m_proxyTypeCombo, 0, Qt::AlignVCenter);
    proxyLayout->addLayout(pHeaderRow);

    // 自定义代理配置子容器
    m_customProxyContainer = new QWidget(proxyCard);
    m_customProxyContainer->setObjectName("customProxyContainer");
    auto* cpLayout = new QVBoxLayout(m_customProxyContainer);
    cpLayout->setContentsMargins(50, 4, 0, 4);
    cpLayout->setSpacing(8);

    auto* hostPortLayout = new QHBoxLayout();
    hostPortLayout->setSpacing(8);

    m_proxyProtocolCombo = new QComboBox(m_customProxyContainer);
    m_proxyProtocolCombo->setView(new QListView(m_proxyProtocolCombo));
    installWheelGuard(m_proxyProtocolCombo);
    m_proxyProtocolCombo->addItem("HTTP", static_cast<int>(ProxyProtocol::Http));
    m_proxyProtocolCombo->addItem("SOCKS5", static_cast<int>(ProxyProtocol::Socks5));
    m_proxyProtocolCombo->setFixedWidth(120);
    hostPortLayout->addWidget(m_proxyProtocolCombo);

    m_proxyHostEdit = new QLineEdit(m_customProxyContainer);
    m_proxyHostEdit->setPlaceholderText("主机或 IP (如 127.0.0.1)");
    hostPortLayout->addWidget(m_proxyHostEdit, 1);

    auto* colonLbl = new QLabel(":", m_customProxyContainer);
    hostPortLayout->addWidget(colonLbl);

    m_proxyPortEdit = new QLineEdit(m_customProxyContainer);
    m_proxyPortEdit->setPlaceholderText("端口 (如 7890)");
    m_proxyPortEdit->setFixedWidth(100);
    hostPortLayout->addWidget(m_proxyPortEdit);

    cpLayout->addLayout(hostPortLayout);

    // 测试连接与反馈行
    auto* testLayout = new QHBoxLayout();
    testLayout->setSpacing(10);

    m_testProxyBtn = new QPushButton("测试连接", m_customProxyContainer);
    m_testProxyBtn->setObjectName("testProxyBtn");
    m_testProxyBtn->setCursor(Qt::PointingHandCursor);
    m_testProxyBtn->setFixedSize(100, 32);
    testLayout->addWidget(m_testProxyBtn);

    m_testProxyIconLbl = new QLabel(m_customProxyContainer);
    m_testProxyIconLbl->setFixedSize(14, 14);
    m_testProxyIconLbl->setAlignment(Qt::AlignCenter);
    m_testProxyIconLbl->hide();
    testLayout->addWidget(m_testProxyIconLbl, 0, Qt::AlignVCenter);

    m_testProxyResultLbl = new QLabel("未测试", m_customProxyContainer);
    m_testProxyResultLbl->setWordWrap(true);
    testLayout->addWidget(m_testProxyResultLbl, 1, Qt::AlignVCenter);
    cpLayout->addLayout(testLayout);

    auto* tipRow = new QHBoxLayout();
    tipRow->setSpacing(6);
    auto* tipIconLbl = new QLabel(m_customProxyContainer);
    tipIconLbl->setFixedSize(14, 14);
    tipIconLbl->setAlignment(Qt::AlignCenter);
    tipRow->addWidget(tipIconLbl, 0, Qt::AlignVCenter);

    auto* pasteHint = new QLabel("提示：支持直接粘贴 http://127.0.0.1:7890，系统将自动识别提取主机与端口。", m_customProxyContainer);
    pasteHint->setObjectName("rowDesc");
    pasteHint->setWordWrap(true);
    tipRow->addWidget(pasteHint, 1, Qt::AlignVCenter);
    cpLayout->addLayout(tipRow);

    QPointer<QLabel> tipIconGuard(tipIconLbl);
    QPointer<HotkeySettingsDialog> selfGuard(this);
    m_themeRefreshers.append([tipIconGuard, selfGuard](bool dark) {
        if (!tipIconGuard || !selfGuard) return;
        tipIconGuard->setPixmap(SvgIconHelper::renderPixmap(
            ":/icons/ui/ui_tip.svg", QSize(14, 14),
            QColor(dark ? "#8E8E98" : "#737373"), selfGuard->devicePixelRatioF()));
    });

    proxyLayout->addWidget(m_customProxyContainer);

    // 动态联动与自动解析
    connect(m_proxyTypeCombo, QOverload<int>::of(&QComboBox::currentIndexChanged), this, [this]() {
        ProxyType t = static_cast<ProxyType>(m_proxyTypeCombo->currentData().toInt());
        m_customProxyContainer->setVisible(t == ProxyType::Custom);
    });

    auto autoParseProxyInput = [this]() {
        QString text = m_proxyHostEdit->text().trimmed();
        QString host;
        quint16 port = 0;
        ProxyProtocol proto = ProxyProtocol::Http;
        if (NetworkProxyManager::parseProxyString(text, host, port, proto)) {
            m_proxyHostEdit->setText(host);
            m_proxyPortEdit->setText(QString::number(port));
            int idx = m_proxyProtocolCombo->findData(static_cast<int>(proto));
            if (idx >= 0) m_proxyProtocolCombo->setCurrentIndex(idx);
        }
    };
    connect(m_proxyHostEdit, &QLineEdit::editingFinished, this, autoParseProxyInput);

    connect(m_testProxyBtn, &QPushButton::clicked, this, [this]() {
        m_testProxyBtn->setEnabled(false);
        m_testProxyState = ProxyTestState::Testing;
        m_testProxyResultLbl->setText("正在测试连接中 (向 github.com 发起请求)...");
        refreshProxyTestResultStyle();

        // 仅使用界面当前参数发起探测，绝不污染已保存的全局代理配置
        const ProxyType t = static_cast<ProxyType>(m_proxyTypeCombo->currentData().toInt());
        const ProxyProtocol p = static_cast<ProxyProtocol>(m_proxyProtocolCombo->currentData().toInt());
        const QString host = m_proxyHostEdit->text().trimmed();
        const quint16 port = static_cast<quint16>(m_proxyPortEdit->text().trimmed().toUInt());

        QPointer<HotkeySettingsDialog> guard(this);
        NetworkProxyManager::instance().testConnectionWithConfig(
            t, p, host, port, "https://github.com",
            [guard](bool ok, qint64 /*ms*/, const QString& msg) {
                if (!guard) return;
                guard->m_testProxyBtn->setEnabled(true);
                guard->m_testProxyState = ok ? ProxyTestState::Success : ProxyTestState::Failed;
                guard->m_testProxyResultLbl->setText(msg);
                guard->refreshProxyTestResultStyle();
            });
    });

    layout->addWidget(proxyCard);

    // ==========================================
    // 8. 软件版本与更新
    // ==========================================
    auto* updateCard = makeCard(contentWidget);
    auto* updateLayout = new QVBoxLayout(updateCard);
    updateLayout->setContentsMargins(14, 12, 14, 12);
    updateLayout->setSpacing(8);

    auto* updateHeader = new QHBoxLayout();
    updateHeader->setSpacing(14);
    auto* updateBadge = createIconBadge(updateCard, ":/icons/ui/ui_update.svg", true);
    updateHeader->addWidget(updateBadge, 0, Qt::AlignVCenter);

    auto* updateTitleLayout = new QVBoxLayout();
    updateTitleLayout->setSpacing(2);
    auto* updateTitle = new QLabel(QString("软件版本与更新 (当前 v%1)").arg(QCoreApplication::applicationVersion()), updateCard);
    updateTitle->setObjectName("settingRowTitle");
    updateTitleLayout->addWidget(updateTitle);
    auto* updateDesc = new QLabel("检查 GitHub 上的最新版本；下载完成后点击「重启并更新」即可自动升级（下载源：GitHub）", updateCard);
    updateDesc->setObjectName("rowDesc");
    updateDesc->setWordWrap(true);
    updateTitleLayout->addWidget(updateDesc);
    updateHeader->addLayout(updateTitleLayout, 1);

    m_checkUpdateBtn = new QPushButton("检查更新", updateCard);
    m_checkUpdateBtn->setObjectName("cardActionBtn");
    m_checkUpdateBtn->setCursor(Qt::PointingHandCursor);
    m_checkUpdateBtn->setFixedSize(100, 32);
    updateHeader->addWidget(m_checkUpdateBtn, 0, Qt::AlignVCenter);
    updateLayout->addLayout(updateHeader);

    m_autoCheckUpdateCheck = new QCheckBox("启动软件时自动静默检查新版本 (推荐)", updateCard);
    m_autoCheckUpdateCheck->setToolTip("开启后将在软件启动数秒后后台静默检查 GitHub Releases，发现新版本时提醒更新");
    updateLayout->addWidget(m_autoCheckUpdateCheck);

    connect(m_checkUpdateBtn, &QPushButton::clicked, this, [this]() {
        m_checkUpdateBtn->setEnabled(false);
        m_checkUpdateBtn->setText("正在检查...");
        UpdateManager::instance().checkForUpdates(false);
    });
    connect(&UpdateManager::instance(), &UpdateManager::checkStarted, this, [this](bool) {
        if (m_checkUpdateBtn) { m_checkUpdateBtn->setEnabled(false); m_checkUpdateBtn->setText("正在检查..."); }
    });
    connect(&UpdateManager::instance(), &UpdateManager::updateAvailable, this, [this](const UpdateInfo&, bool) {
        if (m_checkUpdateBtn) { m_checkUpdateBtn->setEnabled(true); m_checkUpdateBtn->setText("检查更新"); }
    });
    connect(&UpdateManager::instance(), &UpdateManager::noUpdateAvailable, this, [this](bool) {
        if (m_checkUpdateBtn) { m_checkUpdateBtn->setEnabled(true); m_checkUpdateBtn->setText("检查更新"); }
    });
    connect(&UpdateManager::instance(), &UpdateManager::checkFailed, this, [this](const QString&, bool) {
        if (m_checkUpdateBtn) { m_checkUpdateBtn->setEnabled(true); m_checkUpdateBtn->setText("检查更新"); }
    });

    layout->addWidget(updateCard);

    layout->addStretch();
    scroll->setWidget(contentWidget);
    return scroll;
}

QWidget* HotkeySettingsDialog::createHotkeysTab()
{
    auto* scroll = new QScrollArea();
    scroll->setWidgetResizable(true);
    scroll->setFrameShape(QFrame::NoFrame);

    auto* contentWidget = new QWidget();
    contentWidget->setObjectName("settingsContentWidget");
    auto* layout = new QVBoxLayout(contentWidget);
    layout->setContentsMargins(14, 12, 14, 12);
    layout->setSpacing(12);

    auto makeCard = [](QWidget* parent) -> QFrame* {
        auto* card = new QFrame(parent);
        card->setObjectName("settingsCard");
        card->setFrameShape(QFrame::StyledPanel);
        card->setAttribute(Qt::WA_StyledBackground, true);
        return card;
    };

    auto makeSection = [this, makeCard](QWidget* parent, const QString& svgPath, const QString& title) -> QPair<QFrame*, QVBoxLayout*> {
        auto* card = makeCard(parent);
        auto* cLayout = new QVBoxLayout(card);
        cLayout->setContentsMargins(14, 12, 14, 12);
        cLayout->setSpacing(8);
        cLayout->addWidget(createSectionHeader(card, svgPath, title));
        return qMakePair(card, cLayout);
    };

    // 1. 全局热键
    auto s1 = makeSection(contentWidget, ":/icons/ui/ui_globe.svg", "全局热键 (后台随时响应)");
    s1.second->addWidget(createKeyRow("开始截屏", "唤醒全景截屏覆盖层", m_globalSnippingEdit));
    s1.second->addWidget(createKeyRow("一键全屏截图", "直接捕捉整个虚拟桌面 (支持多显示器) 并复制到剪贴板", m_globalFullScreenEdit));
    s1.second->addWidget(createKeyRow("桌面贴图", "剪贴板图像或选区置顶贴图", m_globalPinEdit));
    layout->addWidget(s1.first);

    // 2. 截图操作
    auto s2 = makeSection(contentWidget, ":/icons/ui/ui_snip.svg", "截图操作 (选区建立时生效)");
    s2.second->addWidget(createKeyRow("全屏选择", "截屏时一键选中整个屏幕区域", m_snippingSelectAllEdit));
    s2.second->addWidget(createKeyRow("撤销标注", "撤销上一步绘制的标注图元", m_snippingUndoEdit));
    s2.second->addWidget(createKeyRow("选区贴图", "将当前选区转为置顶贴图", m_snippingPinEdit));
    s2.second->addWidget(createKeyRow("完成复制", "复制截图内容到剪贴板并退出", m_snippingConfirmEdit));
    s2.second->addWidget(createKeyRow("保存截图", "另存为图片文件 (支持 PNG/JPG/GIF/BMP)", m_snippingSaveEdit));
    s2.second->addWidget(createKeyRow("文字识别", "提取选区中的文字内容", m_snippingOcrEdit));
    s2.second->addWidget(createKeyRow("取消截屏", "放弃当前截屏并退出", m_snippingCancelEdit));
    layout->addWidget(s2.first);

    // 3. 标注工具
    auto s3 = makeSection(contentWidget, ":/icons/toolbar/tool_pencil.svg", "标注工具 (单键快速切换)");
    s3.second->addWidget(createKeyRow("矩形框", "绘制空心/实心矩形框", m_toolRectEdit));
    s3.second->addWidget(createKeyRow("箭头", "绘制指示箭头矢量", m_toolArrowEdit));
    s3.second->addWidget(createKeyRow("画笔", "自由涂鸦笔迹", m_toolPencilEdit));
    s3.second->addWidget(createKeyRow("文字", "富文本原地输入标注", m_toolTextEdit));
    s3.second->addWidget(createKeyRow("马赛克", "局部打码脱敏遮罩", m_toolMosaicEdit));
    s3.second->addWidget(createKeyRow("单字修改", "字符就地改字与P图", m_toolCharEdit));
    layout->addWidget(s3.first);

    // 4. 贴图窗口
    auto s4 = makeSection(contentWidget, ":/icons/toolbar/tool_pin.svg", "贴图窗口 (窗口聚焦时响应)");
    s4.second->addWidget(createKeyRow("文字识别", "识别当前贴图窗口中的文字", m_pinOcrEdit));
    s4.second->addWidget(createKeyRow("复制图片", "复制贴图到系统剪贴板", m_pinCopyEdit));
    s4.second->addWidget(createKeyRow("保存图片", "保存贴图为独立图像文件", m_pinSaveEdit));
    s4.second->addWidget(createKeyRow("关闭贴图", "关闭销毁当前置顶贴图窗口", m_pinCloseEdit));
    layout->addWidget(s4.first);

    layout->addStretch();
    scroll->setWidget(contentWidget);
    return scroll;
}

void HotkeySettingsDialog::loadFromConfig()
{
    const auto& c = HotkeyConfig::instance().data();

    // 系统启动偏好
    if (m_autoStartCheck) {
        m_autoStartCheck->setChecked(StartupManager::instance().isAutoStartEnabled());
    }
    if (m_silentStartCheck) {
        m_silentStartCheck->setChecked(StartupManager::instance().isSilentStartEnabled());
    }

    // 通用与外观设置
    ThemeMode curTheme = ThemeManager::instance().themeMode();
    if (curTheme == ThemeMode::Light) m_themeCombo->setCurrentIndex(1);
    else if (curTheme == ThemeMode::Dark) m_themeCombo->setCurrentIndex(2);
    else m_themeCombo->setCurrentIndex(0);

    QSettings& settings = appSettings();
    bool enableSnap = settings.value("Snapping/EnableSmartSnapping", true).toBool();
    m_enableSmartSnappingCheck->setChecked(enableSnap);

    if (m_textCommitModeCombo) {
        int textMode = settings.value("Annotation/TextCommitMode", 0).toInt();
        int idx = m_textCommitModeCombo->findData(textMode);
        if (idx >= 0) m_textCommitModeCombo->setCurrentIndex(idx);
    }

    if (m_simpleTexTokenEdit) {
        m_simpleTexTokenEdit->setText(FormulaOcrManager::instance().simpleTexToken());
    }

    // 网络代理设置加载
    if (m_proxyTypeCombo) {
        ProxyType pType = NetworkProxyManager::instance().proxyType();
        int idx = m_proxyTypeCombo->findData(static_cast<int>(pType));
        if (idx >= 0) m_proxyTypeCombo->setCurrentIndex(idx);
        m_customProxyContainer->setVisible(pType == ProxyType::Custom);
    }
    if (m_proxyProtocolCombo) {
        ProxyProtocol proto = NetworkProxyManager::instance().protocol();
        int idx = m_proxyProtocolCombo->findData(static_cast<int>(proto));
        if (idx >= 0) m_proxyProtocolCombo->setCurrentIndex(idx);
    }
    if (m_proxyHostEdit) {
        m_proxyHostEdit->setText(NetworkProxyManager::instance().host());
    }
    if (m_proxyPortEdit) {
        m_proxyPortEdit->setText(QString::number(NetworkProxyManager::instance().port()));
    }


    // 自定义保存路径加载
    if (m_saveDirEdit) {
        m_saveDirEdit->setText(SavePathManager::instance().customSaveDirectory());
    }
    if (m_rememberSavePathCheck) {
        m_rememberSavePathCheck->setChecked(SavePathManager::instance().rememberLastDirectory());
    }
    updateSavePathUiState();

    if (m_autoCheckUpdateCheck) {
        m_autoCheckUpdateCheck->setChecked(UpdateManager::instance().autoCheckOnStartup());
    }

    // 全局热键
    m_globalSnippingEdit->setKeySequence(QKeySequence(c.globalSnipping));
    m_globalFullScreenEdit->setKeySequence(QKeySequence(c.globalFullScreen));
    m_globalPinEdit->setKeySequence(QKeySequence(c.globalPin));

    // 截屏操作
    m_snippingSelectAllEdit->setKeySequence(QKeySequence(c.snippingSelectAll));
    m_snippingUndoEdit->setKeySequence(QKeySequence(c.snippingUndo));
    m_snippingPinEdit->setKeySequence(QKeySequence(c.snippingPin));
    m_snippingConfirmEdit->setKeySequence(QKeySequence(c.snippingConfirm));
    m_snippingSaveEdit->setKeySequence(QKeySequence(c.snippingSave));
    m_snippingOcrEdit->setKeySequence(QKeySequence(c.snippingOcr));
    m_snippingCancelEdit->setKeySequence(QKeySequence(c.snippingCancel));

    // 标注工具
    m_toolRectEdit->setKeySequence(QKeySequence(c.toolRect));
    m_toolArrowEdit->setKeySequence(QKeySequence(c.toolArrow));
    m_toolPencilEdit->setKeySequence(QKeySequence(c.toolPencil));
    m_toolTextEdit->setKeySequence(QKeySequence(c.toolText));
    m_toolMosaicEdit->setKeySequence(QKeySequence(c.toolMosaic));
    m_toolCharEdit->setKeySequence(QKeySequence(c.toolCharEdit));

    // 贴图窗口
    m_pinCloseEdit->setKeySequence(QKeySequence(c.pinClose));
    m_pinOcrEdit->setKeySequence(QKeySequence(c.pinOcr));
    m_pinCopyEdit->setKeySequence(QKeySequence(c.pinCopy));
    m_pinSaveEdit->setKeySequence(QKeySequence(c.pinSave));
}

void HotkeySettingsDialog::updateSavePathUiState()
{
    if (!m_rememberSavePathCheck) return;

    // 配置了自定义目录后走「一键自动保存」，「自动记忆上次保存位置」不再生效
    const bool autoSave = !m_saveDirEdit || !m_saveDirEdit->text().trimmed().isEmpty();
    m_rememberSavePathCheck->setEnabled(!autoSave);
    m_rememberSavePathCheck->setToolTip(autoSave
        ? QStringLiteral("已配置自定义保存目录，文件将直接保存到该目录，此选项不再生效")
        : QStringLiteral("自动记忆最近一次成功保存的目录，下次打开保存对话框直接定位"));
}

bool HotkeySettingsDialog::saveToConfig()
{
    QString globalSnip = m_globalSnippingEdit->keySequence().toString();
    QString globalPin  = m_globalPinEdit->keySequence().toString();

    // 全局截屏快捷键不能为空
    if (globalSnip.trimmed().isEmpty()) {
        QMessageBox::warning(this, "提示", "全局截屏快捷键不能为空，请录制有效的快捷键。");
        m_tabWidget->setCurrentIndex(1);
        m_globalSnippingEdit->setFocus();
        return false;
    }

    // 全局快捷键冲突校验
    if (!globalPin.trimmed().isEmpty() && globalPin.compare(globalSnip, Qt::CaseInsensitive) == 0) {
        QMessageBox::warning(this, "快捷键冲突", "全局截屏与全局贴图快捷键不能相同，请调整后重新保存。");
        m_tabWidget->setCurrentIndex(1);
        m_globalPinEdit->setFocus();
        return false;
    }

    // 保存系统启动偏好（先保存静默启动开关，再同步开机自启注册表项）
    if (m_silentStartCheck) {
        StartupManager::instance().setSilentStartEnabled(m_silentStartCheck->isChecked());
    }
    if (m_autoStartCheck) {
        QString err;
        if (!StartupManager::instance().setAutoStartEnabled(m_autoStartCheck->isChecked(), &err)) {
            QMessageBox::warning(this, "开机自启动设置失败",
                                 err.isEmpty() ? "无法更新 Windows 开机启动项，请检查系统安全软件或权限限制。" : err);
            return false;
        }
    }

    // 保存外观模式
    int themeIdx = m_themeCombo->currentIndex();
    ThemeMode selectedMode = (themeIdx == 1) ? ThemeMode::Light :
                             (themeIdx == 2) ? ThemeMode::Dark : ThemeMode::Auto;
    ThemeManager::instance().setThemeMode(selectedMode);

    // 保存智能吸附开关
    QSettings& settings = appSettings();
    settings.setValue("Snapping/EnableSmartSnapping", m_enableSmartSnappingCheck->isChecked());

    // 保存文字标注换行提交偏好
    if (m_textCommitModeCombo) {
        settings.setValue("Annotation/TextCommitMode", m_textCommitModeCombo->currentData().toInt());
    }

    // 保存 SimpleTeX 公式识别授权 Token
    if (m_simpleTexTokenEdit) {
        FormulaOcrManager::instance().setSimpleTexToken(m_simpleTexTokenEdit->text());
    }

    // 保存网络代理配置并立即全局生效
    if (m_proxyTypeCombo) {
        ProxyType t = static_cast<ProxyType>(m_proxyTypeCombo->currentData().toInt());
        NetworkProxyManager::instance().setProxyType(t);
    }
    if (m_proxyProtocolCombo) {
        ProxyProtocol p = static_cast<ProxyProtocol>(m_proxyProtocolCombo->currentData().toInt());
        NetworkProxyManager::instance().setProtocol(p);
    }
    if (m_proxyHostEdit) {
        NetworkProxyManager::instance().setHost(m_proxyHostEdit->text().trimmed());
    }
    if (m_proxyPortEdit) {
        quint16 pt = static_cast<quint16>(m_proxyPortEdit->text().trimmed().toUInt());
        if (pt >= 1 && pt <= 65535) {
            NetworkProxyManager::instance().setPort(pt);
        }
    }
    NetworkProxyManager::instance().apply();


    // 保存自定义保存路径与记忆策略
    if (m_saveDirEdit) {
        SavePathManager::instance().setCustomSaveDirectory(m_saveDirEdit->text().trimmed());
    }
    if (m_rememberSavePathCheck) {
        SavePathManager::instance().setRememberLastDirectory(m_rememberSavePathCheck->isChecked());
    }
    if (m_autoCheckUpdateCheck) {
        UpdateManager::instance().setAutoCheckOnStartup(m_autoCheckUpdateCheck->isChecked());
    }

    HotkeyConfigData d;
    d.globalSnipping = globalSnip;
    d.globalPin      = globalPin;
    d.globalFullScreen = m_globalFullScreenEdit ? m_globalFullScreenEdit->keySequence().toString() : "F2";

    d.snippingSelectAll = m_snippingSelectAllEdit ? m_snippingSelectAllEdit->keySequence().toString() : "Ctrl+A";
    d.snippingUndo      = m_snippingUndoEdit->keySequence().toString();
    d.snippingPin     = m_snippingPinEdit->keySequence().toString();
    d.snippingConfirm = m_snippingConfirmEdit->keySequence().toString();
    d.snippingSave    = m_snippingSaveEdit->keySequence().toString();
    d.snippingOcr     = m_snippingOcrEdit->keySequence().toString();
    d.snippingCancel  = m_snippingCancelEdit->keySequence().toString();

    d.toolRect   = m_toolRectEdit->keySequence().toString();
    d.toolArrow  = m_toolArrowEdit->keySequence().toString();
    d.toolPencil = m_toolPencilEdit->keySequence().toString();
    d.toolText   = m_toolTextEdit->keySequence().toString();
    d.toolMosaic = m_toolMosaicEdit->keySequence().toString();
    d.toolCharEdit = m_toolCharEdit->keySequence().toString();

    d.pinClose = m_pinCloseEdit->keySequence().toString();
    d.pinOcr   = m_pinOcrEdit->keySequence().toString();
    d.pinCopy  = m_pinCopyEdit->keySequence().toString();
    d.pinSave  = m_pinSaveEdit->keySequence().toString();

    HotkeyConfig::instance().setData(d);
    emit hotkeysSaved();
    return true;
}

void HotkeySettingsDialog::resetAllDefaults()
{
    int ret = QMessageBox::question(this, "确认恢复", "确定要将所有操作快捷键恢复为官方默认预设吗？",
                                    QMessageBox::Yes | QMessageBox::No, QMessageBox::No);
    if (ret == QMessageBox::Yes) {
        HotkeyConfig::instance().resetToDefaults();
        if (m_textCommitModeCombo) {
            m_textCommitModeCombo->setCurrentIndex(0);
        }
        if (m_simpleTexTokenEdit) {
            m_simpleTexTokenEdit->clear();
            FormulaOcrManager::instance().setSimpleTexToken("");
        }
        if (m_proxyTypeCombo) {
            m_proxyTypeCombo->setCurrentIndex(0);
            NetworkProxyManager::instance().setProxyType(ProxyType::System);
            NetworkProxyManager::instance().apply();
        }
        if (m_autoCheckUpdateCheck) {
            m_autoCheckUpdateCheck->setChecked(true);
            UpdateManager::instance().setAutoCheckOnStartup(true);
        }
        StartupManager::instance().setSilentStartEnabled(false);
        StartupManager::instance().setAutoStartEnabled(false);
        QSettings& settings = appSettings();
        settings.setValue("Annotation/TextCommitMode", 0);
        loadFromConfig();
        emit hotkeysSaved();
    }
}
