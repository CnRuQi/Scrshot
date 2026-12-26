#include "formula_result_dialog.h"
#include "../../core/formula/formula_format_helper.h"
#include "../../core/theme_manager.h"
#include "../common/svg_icon_helper.h"
#include "../plugin/plugin_market_dialog.h"
#include "../wheel_guard.h"
#include <QApplication>
#include <QClipboard>
#include <QTimer>
#include <QMessageBox>
#include <QInputDialog>
#include <QPointer>
#include <QListView>
#include <QDebug>

namespace {
constexpr const char* kMiuixFont = "'MiSans', 'Segoe UI Variable', 'Segoe UI', 'Microsoft YaHei UI', sans-serif";
}

FormulaResultDialog::FormulaResultDialog(QWidget* parent)
    : QDialog(parent)
{
    setWindowFlags(Qt::Window | Qt::WindowCloseButtonHint | Qt::WindowTitleHint | Qt::WindowMinMaxButtonsHint);
    setWindowTitle("数学公式识别与转换 - Scrshot");
    resize(960, 640);
    setMinimumSize(780, 500);

    // 同步 Windows 原生标题栏深色样式
    ThemeManager::installDarkTitleBar(this);

    setupUi();
}

void FormulaResultDialog::setupUi()
{
    auto* mainLayout = new QVBoxLayout(this);
    mainLayout->setContentsMargins(18, 16, 18, 16);
    mainLayout->setSpacing(12);

    // ==========================================
    // 顶部控制栏 (Header Bar)
    // ==========================================
    auto* topHeaderLayout = new QHBoxLayout();
    topHeaderLayout->setSpacing(10);

    m_titleIconBadge = new QLabel(this);
    m_titleIconBadge->setObjectName("formulaIconBadge");
    m_titleIconBadge->setFixedSize(36, 36);
    m_titleIconBadge->setAlignment(Qt::AlignCenter);
    m_titleIconBadge->setAttribute(Qt::WA_StyledBackground, true);
    topHeaderLayout->addWidget(m_titleIconBadge, 0, Qt::AlignVCenter);

    m_titleLabel = new QLabel("公式识别与转换", this);
    topHeaderLayout->addWidget(m_titleLabel, 0, Qt::AlignVCenter);

    m_badgeLabel = new QLabel("LaTeX / MathML / Word", this);
    topHeaderLayout->addWidget(m_badgeLabel, 0, Qt::AlignVCenter);

    topHeaderLayout->addStretch();

    m_modeLabel = new QLabel("识别通道", this);
    topHeaderLayout->addWidget(m_modeLabel, 0, Qt::AlignVCenter);

    m_engineCombo = new QComboBox(this);
    m_engineCombo->setView(new QListView(m_engineCombo));
    installWheelGuard(m_engineCombo);
    m_engineCombo->setFixedWidth(205);
    refreshEngineComboState();

    connect(m_engineCombo, QOverload<int>::of(&QComboBox::currentIndexChanged), this, [this](int) {
        const QString selectedMode = m_engineCombo->currentData().toString();
        if (selectedMode == "Offline_missing") {
            auto reply = QMessageBox::information(
                this, "提示",
                "RapidLaTeXOCR 离线公式识别引擎尚未安装。\n是否打开插件中心一键安装？",
                QMessageBox::Ok | QMessageBox::Cancel
            );
            if (reply == QMessageBox::Ok) {
                PluginMarketDialog::showSingleton();
            }
            const int onlineIdx = m_engineCombo->findData("Online");
            if (onlineIdx >= 0) m_engineCombo->setCurrentIndex(onlineIdx);
            return;
        }

        FormulaOcrManager::instance().setPreferredMode(selectedMode);
        if (!m_sourceImage.isNull()) {
            startRecognition(m_sourceImage, m_dpr);
        }
    });
    topHeaderLayout->addWidget(m_engineCombo);

    m_tokenBtn = new QPushButton("配置 Token", this);
    m_tokenBtn->setCursor(Qt::PointingHandCursor);
    m_tokenBtn->setFixedHeight(32);
    m_tokenBtn->setIconSize(QSize(15, 15));
    m_tokenBtn->setToolTip("配置 SimpleTeX 授权 Token (可在 simpletex.cn 免费申请，每月赠送上千次调用)");
    connect(m_tokenBtn, &QPushButton::clicked, this, &FormulaResultDialog::onTokenConfigClicked);
    topHeaderLayout->addWidget(m_tokenBtn);

    mainLayout->addLayout(topHeaderLayout);

    // ==========================================
    // 核心垂直分割器 (Top Comparison / Bottom Code)
    // ==========================================
    auto* vSplitter = new QSplitter(Qt::Vertical, this);
    vSplitter->setChildrenCollapsible(false);

    auto* hSplitter = new QSplitter(Qt::Horizontal, vSplitter);
    hSplitter->setChildrenCollapsible(false);

    // 左侧卡片：原图
    auto* leftBox = new QWidget(hSplitter);
    auto* leftLayout = new QVBoxLayout(leftBox);
    leftLayout->setContentsMargins(0, 0, 6, 0);
    leftLayout->setSpacing(6);

    auto* origHeader = new QHBoxLayout();
    m_origTitle = new QLabel("选区原图", leftBox);
    m_origTitle->setObjectName("sectionTitle");
    origHeader->addWidget(m_origTitle, 0, Qt::AlignVCenter);
    origHeader->addStretch();
    leftLayout->addLayout(origHeader);

    m_originalScrollArea = new QScrollArea(leftBox);
    m_originalScrollArea->setWidgetResizable(true);
    m_originalScrollArea->setAlignment(Qt::AlignCenter);
    m_originalImgLabel = new QLabel(m_originalScrollArea);
    m_originalImgLabel->setAlignment(Qt::AlignCenter);
    m_originalScrollArea->setWidget(m_originalImgLabel);
    leftLayout->addWidget(m_originalScrollArea, 1);

    hSplitter->addWidget(leftBox);

    // 右侧卡片：公式渲染预览 (离线模式禁用自动外发，按需点击)
    auto* rightBox = new QWidget(hSplitter);
    auto* rightLayout = new QVBoxLayout(rightBox);
    rightLayout->setContentsMargins(6, 0, 0, 0);
    rightLayout->setSpacing(6);

    auto* prevHeader = new QHBoxLayout();
    prevHeader->setSpacing(8);
    m_previewTitle = new QLabel("公式渲染预览", rightBox);
    m_previewTitle->setObjectName("sectionTitle");
    prevHeader->addWidget(m_previewTitle, 0, Qt::AlignVCenter);
    prevHeader->addStretch();

    m_onlineRenderBtn = new QPushButton("在线渲染预览", rightBox);
    m_onlineRenderBtn->setCursor(Qt::PointingHandCursor);
    m_onlineRenderBtn->setFixedHeight(28);
    m_onlineRenderBtn->setIconSize(QSize(14, 14));
    m_onlineRenderBtn->setToolTip("手动将当前 LaTeX 发送至 codecogs.com 渲染高清预览图");
    m_onlineRenderBtn->hide();
    connect(m_onlineRenderBtn, &QPushButton::clicked, this, [this]() {
        const QString latex = m_latexEdit ? m_latexEdit->toPlainText().trimmed() : QString();
        if (!latex.isEmpty()) {
            renderOnlinePreview(latex);
        }
    });
    prevHeader->addWidget(m_onlineRenderBtn, 0, Qt::AlignVCenter);
    rightLayout->addLayout(prevHeader);

    m_renderedScrollArea = new QScrollArea(rightBox);
    m_renderedScrollArea->setWidgetResizable(true);
    m_renderedScrollArea->setAlignment(Qt::AlignCenter);
    m_renderedFormulaLabel = new QLabel("等待公式识别结果...", m_renderedScrollArea);
    m_renderedFormulaLabel->setAlignment(Qt::AlignCenter);
    m_renderedFormulaLabel->setWordWrap(true);
    m_renderedFormulaLabel->setContentsMargins(16, 16, 16, 16);
    m_renderedScrollArea->setWidget(m_renderedFormulaLabel);
    rightLayout->addWidget(m_renderedScrollArea, 1);

    hSplitter->addWidget(rightBox);
    hSplitter->setSizes({460, 460});
    vSplitter->addWidget(hSplitter);

    // 下半部卡片：LaTeX 源码与微调编辑
    auto* codeBox = new QWidget(vSplitter);
    auto* codeLayout = new QVBoxLayout(codeBox);
    codeLayout->setContentsMargins(0, 8, 0, 0);
    codeLayout->setSpacing(6);

    auto* codeHeaderLayout = new QHBoxLayout();
    m_codeTitle = new QLabel("LaTeX 源码 (可直接修改编辑)", codeBox);
    m_codeTitle->setObjectName("sectionTitle");
    codeHeaderLayout->addWidget(m_codeTitle, 0, Qt::AlignVCenter);
    codeHeaderLayout->addStretch();
    codeLayout->addLayout(codeHeaderLayout);

    m_latexEdit = new QPlainTextEdit(codeBox);
    m_latexEdit->setPlaceholderText("公式识别完成后，LaTeX 代码将在此呈现并支持编辑修改...");
    codeLayout->addWidget(m_latexEdit, 1);

    vSplitter->addWidget(codeBox);
    vSplitter->setSizes({250, 270});
    mainLayout->addWidget(vSplitter, 1);

    // ==========================================
    // 底部工具与动作栏 (Footer Action Bar)
    // ==========================================
    auto* bottomLayout = new QHBoxLayout();
    bottomLayout->setSpacing(10);

    m_statusLabel = new QLabel("就绪", this);
    bottomLayout->addWidget(m_statusLabel);
    bottomLayout->addStretch();

    m_copyLatexBtn = new QPushButton("复制 LaTeX", this);
    m_copyLatexBtn->setCursor(Qt::PointingHandCursor);
    m_copyLatexBtn->setFixedHeight(34);
    m_copyLatexBtn->setIconSize(QSize(14, 14));
    m_copyLatexBtn->setToolTip("复制纯净 LaTeX 公式代码");
    connect(m_copyLatexBtn, &QPushButton::clicked, this, [this]() {
        const QString text = m_latexEdit->toPlainText().trimmed();
        if (text.isEmpty()) return;
        QApplication::clipboard()->setText(text);
        m_copyLatexTemp = true;
        m_copyLatexBtn->setText("已复制");
        refreshIcons();
        QTimer::singleShot(1500, this, [this]() {
            m_copyLatexTemp = false;
            if (m_copyLatexBtn) {
                m_copyLatexBtn->setText("复制 LaTeX");
                refreshIcons();
            }
        });
    });
    bottomLayout->addWidget(m_copyLatexBtn);

    m_copyMarkdownBtn = new QPushButton("复制 Markdown", this);
    m_copyMarkdownBtn->setCursor(Qt::PointingHandCursor);
    m_copyMarkdownBtn->setFixedHeight(34);
    m_copyMarkdownBtn->setIconSize(QSize(14, 14));
    m_copyMarkdownBtn->setToolTip("复制为 $$ ... $$ 块级 Markdown 公式语法");
    connect(m_copyMarkdownBtn, &QPushButton::clicked, this, [this]() {
        const QString text = m_latexEdit->toPlainText().trimmed();
        if (text.isEmpty()) return;
        QApplication::clipboard()->setText(FormulaFormatHelper::toBlockMarkdown(text));
        m_copyMarkdownTemp = true;
        m_copyMarkdownBtn->setText("已复制");
        refreshIcons();
        QTimer::singleShot(1500, this, [this]() {
            m_copyMarkdownTemp = false;
            if (m_copyMarkdownBtn) {
                m_copyMarkdownBtn->setText("复制 Markdown");
                refreshIcons();
            }
        });
    });
    bottomLayout->addWidget(m_copyMarkdownBtn);

    m_copyWordBtn = new QPushButton("复制 Word (MathML)", this);
    m_copyWordBtn->setObjectName("wordBtn");
    m_copyWordBtn->setCursor(Qt::PointingHandCursor);
    m_copyWordBtn->setFixedHeight(34);
    m_copyWordBtn->setIconSize(QSize(14, 14));
    m_copyWordBtn->setToolTip("复制为标准 MathML XML，切换至 Microsoft Word 后直接 Ctrl+V 转为原生公式");
    connect(m_copyWordBtn, &QPushButton::clicked, this, [this]() {
        const QString text = m_latexEdit->toPlainText().trimmed();
        if (text.isEmpty()) return;
        QApplication::clipboard()->setText(FormulaFormatHelper::toWordMathML(text));
        m_copyWordTemp = true;
        m_copyWordBtn->setText("已复制");
        refreshIcons();
        QTimer::singleShot(1500, this, [this]() {
            m_copyWordTemp = false;
            if (m_copyWordBtn) {
                m_copyWordBtn->setText("复制 Word (MathML)");
                refreshIcons();
            }
        });
    });
    bottomLayout->addWidget(m_copyWordBtn);

    m_closeBtn = new QPushButton("关闭", this);
    m_closeBtn->setCursor(Qt::PointingHandCursor);
    m_closeBtn->setFixedHeight(34);
    connect(m_closeBtn, &QPushButton::clicked, this, &QDialog::accept);
    bottomLayout->addWidget(m_closeBtn);

    mainLayout->addLayout(bottomLayout);

    applyTheme();
    connect(&ThemeManager::instance(), &ThemeManager::themeChanged, this, [this](bool) {
        applyTheme();
    });
}

void FormulaResultDialog::refreshIcons()
{
    const bool dark = ThemeManager::instance().isDarkMode();
    const qreal dpr = devicePixelRatioF();
    const QColor normalFg(dark ? "#F2F2F5" : "#1A1A1A");
    const QColor accentFg(dark ? "#7DB4FF" : "#1D66DB");

    if (m_titleIconBadge) {
        m_titleIconBadge->setStyleSheet(
            QString("QLabel#formulaIconBadge { background-color: %1; border: none; border-radius: 10px; }")
                .arg(dark ? "#1A2B48" : "#EBF3FF"));
        m_titleIconBadge->setPixmap(SvgIconHelper::renderPixmap(
            ":/icons/toolbar/tool_formula.svg", QSize(18, 18), accentFg, dpr));
    }
    if (m_tokenBtn) {
        m_tokenBtn->setIcon(SvgIconHelper::createIcon(
            ":/icons/ui/ui_settings.svg", QSize(15, 15), normalFg, dpr));
    }
    if (m_onlineRenderBtn) {
        m_onlineRenderBtn->setIcon(SvgIconHelper::createIcon(
            ":/icons/ui/ui_globe.svg", QSize(14, 14), accentFg, dpr));
    }
    if (m_copyLatexBtn) {
        m_copyLatexBtn->setIcon(SvgIconHelper::createIcon(
            m_copyLatexTemp ? ":/icons/ui/ui_check.svg" : ":/icons/ui/ui_copy.svg",
            QSize(14, 14), normalFg, dpr));
    }
    if (m_copyMarkdownBtn) {
        m_copyMarkdownBtn->setIcon(SvgIconHelper::createIcon(
            m_copyMarkdownTemp ? ":/icons/ui/ui_check.svg" : ":/icons/ui/ui_copy.svg",
            QSize(14, 14), normalFg, dpr));
    }
    if (m_copyWordBtn) {
        m_copyWordBtn->setIcon(SvgIconHelper::createIcon(
            m_copyWordTemp ? ":/icons/ui/ui_check.svg" : ":/icons/ui/ui_copy.svg",
            QSize(14, 14), QColor("#FFFFFF"), dpr));
    }
}

void FormulaResultDialog::applyTheme()
{
    setStyleSheet(ThemeManager::instance().getFormulaDialogStyle());
    const bool dark = ThemeManager::instance().isDarkMode();

    if (m_titleLabel) {
        m_titleLabel->setStyleSheet(
            QString("font-size: 18px; font-weight: 700; color: %1; font-family: %2;")
                .arg(dark ? "#F2F2F5" : "#1A1A1A", kMiuixFont));
    }
    if (m_badgeLabel) {
        m_badgeLabel->setStyleSheet(dark
            ? "background-color: #1A2B48; color: #7DB4FF; font-size: 11px; font-weight: 600; padding: 3px 9px; border-radius: 8px;"
            : "background-color: #EBF3FF; color: #1D66DB; font-size: 11px; font-weight: 600; padding: 3px 9px; border-radius: 8px;");
    }
    if (m_modeLabel) {
        m_modeLabel->setStyleSheet(
            QString("color: %1; font-size: 12px; font-weight: 600;").arg(dark ? "#A0A0A8" : "#666666"));
    }
    const QString sectionStyle = QString("font-size: 13px; font-weight: 600; color: %1;").arg(dark ? "#F2F2F5" : "#1A1A1A");
    if (m_origTitle) m_origTitle->setStyleSheet(sectionStyle);
    if (m_previewTitle) m_previewTitle->setStyleSheet(sectionStyle);
    if (m_codeTitle) m_codeTitle->setStyleSheet(sectionStyle);

    if (m_statusLabel) {
        m_statusLabel->setStyleSheet(
            QString("color: %1; font-size: 12px; font-weight: 400;").arg(dark ? "#A0A0A8" : "#666666"));
    }
    const QString cardScrollStyle = dark
        ? "QScrollArea { background-color: #1C1C1E; border: 1px solid #2C2C30; border-radius: 16px; }"
        : "QScrollArea { background-color: #FFFFFF; border: 1px solid #EAEAEF; border-radius: 16px; }";
    if (m_originalScrollArea) {
        m_originalScrollArea->setStyleSheet(cardScrollStyle);
        if (m_originalScrollArea->viewport()) {
            m_originalScrollArea->viewport()->setStyleSheet("background: transparent;");
        }
    }
    if (m_renderedScrollArea) {
        m_renderedScrollArea->setStyleSheet(cardScrollStyle);
        if (m_renderedScrollArea->viewport()) {
            m_renderedScrollArea->viewport()->setStyleSheet("background: transparent;");
        }
    }
    if (m_latexEdit) {
        m_latexEdit->setStyleSheet(
            dark ? "QPlainTextEdit { background-color: #1C1C1E; color: #7DB4FF; border: 1px solid #2C2C30; border-radius: 16px; "
                   "padding: 12px 14px; font-family: 'Cascadia Code', 'Consolas', monospace; font-size: 13px; line-height: 1.55; "
                   "selection-background-color: #1A2B48; selection-color: #FFFFFF; }"
                   "QPlainTextEdit:focus { border-color: #4C91FF; }"
                 : "QPlainTextEdit { background-color: #FFFFFF; color: #1A1A1A; border: 1px solid #EAEAEF; border-radius: 16px; "
                   "padding: 12px 14px; font-family: 'Cascadia Code', 'Consolas', monospace; font-size: 13px; line-height: 1.55; "
                   "selection-background-color: #EBF3FF; selection-color: #1D66DB; }"
                   "QPlainTextEdit:focus { border-color: #3482FF; }");
    }
    if (m_renderedFormulaLabel && m_renderedFormulaLabel->pixmap().isNull()) {
        m_renderedFormulaLabel->setStyleSheet(
            QString("color: %1; font-size: 13px; font-weight: 400;").arg(dark ? "#A0A0A8" : "#666666"));
    }
    if (m_onlineRenderBtn) {
        m_onlineRenderBtn->setStyleSheet(
            dark ? "QPushButton { background-color: #1A2B48; color: #7DB4FF; border: none; border-radius: 10px; padding: 4px 12px; font-size: 12px; font-weight: 600; }"
                   "QPushButton:hover { background-color: #243B63; }"
                   "QPushButton:disabled { background-color: #262629; color: #8E8E98; }"
                 : "QPushButton { background-color: #EBF3FF; color: #1D66DB; border: none; border-radius: 10px; padding: 4px 12px; font-size: 12px; font-weight: 600; }"
                   "QPushButton:hover { background-color: #DCEAFF; }"
                   "QPushButton:disabled { background-color: #F0F0F3; color: #737373; }");
    }
    if (m_copyWordBtn) {
        m_copyWordBtn->setStyleSheet(
            dark ? "QPushButton { background-color: #4C91FF; color: #FFFFFF; border: none; border-radius: 10px; padding: 6px 16px; font-size: 12px; font-weight: 600; }"
                   "QPushButton:hover { background-color: #3A82F6; }"
                   "QPushButton:pressed { background-color: #256CE0; }"
                 : "QPushButton { background-color: #3482FF; color: #FFFFFF; border: none; border-radius: 10px; padding: 6px 16px; font-size: 12px; font-weight: 600; }"
                   "QPushButton:hover { background-color: #2270F0; }"
                   "QPushButton:pressed { background-color: #185ED6; }");
    }

    refreshIcons();
}

void FormulaResultDialog::onTokenConfigClicked()
{
    const QString currentToken = FormulaOcrManager::instance().simpleTexToken();
    bool ok = false;
    const QString text = QInputDialog::getText(
        this,
        "SimpleTeX Token 配置",
        "请输入 SimpleTeX 授权 Token (免费申请地址: https://simpletex.cn):\n填入后即可永久解锁每月上千次免费高精度在线公式识别：",
        QLineEdit::Normal,
        currentToken,
        &ok
    );
    if (ok) {
        FormulaOcrManager::instance().setSimpleTexToken(text.trimmed());
        QMessageBox::information(this, "提示", "SimpleTeX Token 配置已成功保存！");
        if (!m_sourceImage.isNull()) {
            startRecognition(m_sourceImage, m_dpr);
        }
    }
}

void FormulaResultDialog::refreshEngineComboState()
{
    if (!m_engineCombo) return;
    QSignalBlocker blocker(m_engineCombo);
    m_engineCombo->clear();

    m_engineCombo->addItem("在线云端通道 (高速·免模型)", "Online");

    const bool offlineReady = FormulaOcrManager::instance().isOfflinePluginReady();
    if (offlineReady) {
        m_engineCombo->addItem("本地离线插件 (RapidLaTeX)", "Offline");
    } else {
        m_engineCombo->addItem("本地离线插件 (未安装)", "Offline_missing");
    }

    const QString pref = FormulaOcrManager::instance().preferredMode();
    const int idx = m_engineCombo->findData(pref);
    if (idx >= 0) {
        m_engineCombo->setCurrentIndex(idx);
    } else {
        m_engineCombo->setCurrentIndex(0);
    }
}

void FormulaResultDialog::renderOnlinePreview(const QString& latex)
{
    if (latex.trimmed().isEmpty() || !m_renderedFormulaLabel) return;

    if (m_onlineRenderBtn) {
        m_onlineRenderBtn->setEnabled(false);
    }
    m_renderedFormulaLabel->clear();
    m_renderedFormulaLabel->setText("正在生成在线矢量预览...");
    applyTheme();

    QPointer<FormulaResultDialog> guard(this);
    FormulaOcrManager::instance().renderFormulaAsync(latex, [guard](bool success, const QByteArray& imgData, const QString& mimeType) {
        Q_UNUSED(mimeType);
        if (!guard) return;
        if (guard->m_onlineRenderBtn) {
            guard->m_onlineRenderBtn->setEnabled(true);
        }
        if (!success || imgData.isEmpty()) {
            guard->m_renderedFormulaLabel->setText(guard->m_latexEdit->toPlainText());
            return;
        }

        QPixmap previewPix;
        if (previewPix.loadFromData(imgData)) {
            const qreal screenDpr = guard->devicePixelRatioF();
            const qreal targetDpr = (screenDpr >= 2.0) ? (300.0 / 96.0) : 2.5;
            previewPix.setDevicePixelRatio(targetDpr);
            guard->m_renderedFormulaLabel->setPixmap(previewPix);
        } else {
            guard->m_renderedFormulaLabel->setText(guard->m_latexEdit->toPlainText());
        }
    });
}

void FormulaResultDialog::startRecognition(const QPixmap& pixmap, qreal dpr)
{
    m_sourceImage = pixmap;
    m_dpr = dpr;

    if (m_originalImgLabel) {
        m_originalImgLabel->setPixmap(pixmap);
    }

    m_latexEdit->setPlainText("正在识别数学公式中，请稍候...");
    m_renderedFormulaLabel->clear();
    m_renderedFormulaLabel->setText("公式正在生成中...");
    m_statusLabel->setText("正在连接通道并提取公式结构...");
    if (m_onlineRenderBtn) {
        m_onlineRenderBtn->hide();
    }

    QPointer<FormulaResultDialog> guard(this);
    const quint64 thisRequestSeq = ++m_requestSeq;
    FormulaOcrManager::instance().recognizeAsync(pixmap.toImage(), dpr, [guard, thisRequestSeq](const FormulaOcrResult& res) {
        if (!guard || guard->m_requestSeq != thisRequestSeq) return; // 旧请求迟到，丢弃
        guard->m_lastResult = res;

        if (!res.success) {
            guard->m_latexEdit->setPlainText(QString("识别提示: %1").arg(res.errorMessage));
            guard->m_statusLabel->setText(QString("未提取到公式 | 通道: %1").arg(res.engineName));
            guard->m_renderedFormulaLabel->clear();
            guard->m_renderedFormulaLabel->setText("选区内未提取到有效公式");
            if (guard->m_onlineRenderBtn) guard->m_onlineRenderBtn->hide();

            if (res.isAuthError && FormulaOcrManager::instance().isOfflinePluginReady()) {
                auto reply = QMessageBox::question(
                    guard,
                    "在线通道未授权",
                    res.errorMessage + "\n\n检测到本地已安装离线公式识别插件 (RapidLaTeX)，是否立即切换至本地离线插件进行识别？",
                    QMessageBox::Yes | QMessageBox::No,
                    QMessageBox::Yes
                );
                if (!guard) return;
                if (reply == QMessageBox::Yes) {
                    FormulaOcrManager::instance().setPreferredMode("Offline");
                    guard->refreshEngineComboState();
                    guard->startRecognition(guard->m_sourceImage, guard->m_dpr);
                }
            }
            return;
        }

        guard->m_latexEdit->setPlainText(res.latex);
        guard->m_statusLabel->setText(QString("耗时: %1ms | 通道: %2").arg(res.elapsedMs).arg(res.engineName));

        if (res.latex.trimmed().isEmpty()) {
            guard->m_renderedFormulaLabel->clear();
            guard->m_renderedFormulaLabel->setText("未提取到公式内容");
            if (guard->m_onlineRenderBtn) guard->m_onlineRenderBtn->hide();
            return;
        }

        // Must-Fix #7: 离线模式禁止自动向 codecogs.com 发送 LaTeX，仅在用户主动点击后渲染
        if (res.isOffline) {
            guard->m_renderedFormulaLabel->clear();
            guard->m_renderedFormulaLabel->setText("离线模式已禁用在线渲染以保护隐私");
            const bool dark = ThemeManager::instance().isDarkMode();
            guard->m_renderedFormulaLabel->setStyleSheet(
                QString("color: %1; font-size: 13px; font-weight: 400;").arg(dark ? "#A0A0A8" : "#666666"));
            if (guard->m_onlineRenderBtn) {
                guard->m_onlineRenderBtn->setEnabled(true);
                guard->m_onlineRenderBtn->show();
            }
            return;
        }

        if (guard->m_onlineRenderBtn) {
            guard->m_onlineRenderBtn->hide();
        }
        guard->renderOnlinePreview(res.latex);
    });
}
