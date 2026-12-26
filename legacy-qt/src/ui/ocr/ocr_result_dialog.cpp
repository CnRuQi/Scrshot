#include "ocr_result_dialog.h"
#include "../../core/ocr/ocr_manager.h"
#include "../../core/translation/translation_plugin_manager.h"
#include "../../core/fund/fund_sniffer.h"
#include "../../core/theme_manager.h"
#include "../common/svg_icon_helper.h"
#include "../plugin/plugin_market_dialog.h"
#include "../wheel_guard.h"
#include <QApplication>
#include <QClipboard>
#include <QDesktopServices>
#include <QUrl>
#include <QTimer>
#include <QPainter>
#include <QRegularExpression>
#include <QMessageBox>
#include <QListView>
#include <QPointer>
#include <QDebug>

namespace {
constexpr const char* kMiuixFont = "'MiSans', 'Segoe UI Variable', 'Segoe UI', 'Microsoft YaHei UI', sans-serif";
}

// -------------------------------------------------------------
// OcrImagePreviewWidget: 左侧原图对比与识别框高亮挂件
// -------------------------------------------------------------
OcrImagePreviewWidget::OcrImagePreviewWidget(QWidget* parent)
    : QWidget(parent)
{
    setAttribute(Qt::WA_OpaquePaintEvent, false);
    setStyleSheet("background-color: transparent;");
    setSizePolicy(QSizePolicy::Expanding, QSizePolicy::Expanding);
}

void OcrImagePreviewWidget::setImage(const QPixmap& pixmap)
{
    m_pixmap = pixmap;
    if (!m_pixmap.isNull()) {
        qreal dpr = m_pixmap.devicePixelRatio();
        if (dpr <= 0.0) dpr = 1.0;
        const int w = static_cast<int>(m_pixmap.width() / dpr);
        const int h = static_cast<int>(m_pixmap.height() / dpr);
        setMinimumSize(w, h);
    }
    update();
}

QSize OcrImagePreviewWidget::sizeHint() const
{
    if (!m_pixmap.isNull()) {
        qreal dpr = m_pixmap.devicePixelRatio();
        if (dpr <= 0.0) dpr = 1.0;
        return QSize(static_cast<int>(m_pixmap.width() / dpr), static_cast<int>(m_pixmap.height() / dpr));
    }
    return QSize(400, 300);
}

void OcrImagePreviewWidget::setResult(const OcrResult& result)
{
    m_result = result;
    update();
}

void OcrImagePreviewWidget::setShowBoundingBoxes(bool show)
{
    if (m_showBoundingBoxes != show) {
        m_showBoundingBoxes = show;
        update();
    }
}

void OcrImagePreviewWidget::paintEvent(QPaintEvent* event)
{
    Q_UNUSED(event);
    QPainter painter(this);
    painter.setRenderHint(QPainter::Antialiasing, true);

    const bool dark = ThemeManager::instance().isDarkMode();

    if (m_pixmap.isNull()) {
        painter.fillRect(rect(), QColor(dark ? "#1C1C1E" : "#FFFFFF"));
        painter.setPen(QColor(dark ? "#8E8E98" : "#737373"));
        painter.drawText(rect(), Qt::AlignCenter, "暂无图像");
        return;
    }

    qreal dpr = m_pixmap.devicePixelRatio();
    if (dpr <= 0.0) dpr = 1.0;
    const int imgW = static_cast<int>(m_pixmap.width() / dpr);
    const int imgH = static_cast<int>(m_pixmap.height() / dpr);

    // 居中偏移量：使拖动拉大左侧预览区域时，图像自然平滑居中展现
    const int offsetX = qMax(0, (width() - imgW) / 2);
    const int offsetY = qMax(0, (height() - imgH) / 2);

    const QRect targetRect(offsetX, offsetY, imgW, imgH);
    painter.drawPixmap(targetRect, m_pixmap);

    if (m_showBoundingBoxes && m_result.success) {
        const QColor accent(dark ? "#4C91FF" : "#3482FF");
        QColor boxColor = accent;
        boxColor.setAlpha(210);
        QColor fillColor = accent;
        fillColor.setAlpha(dark ? 40 : 28);
        QPen boxPen(boxColor, 1.5, Qt::SolidLine, Qt::RoundCap, Qt::RoundJoin);

        for (const auto& line : m_result.lines) {
            const QRect box = line.logicalBox.isValid() ? line.logicalBox : line.boundingBox;
            if (box.isValid()) {
                const QRect adjustedBox = box.translated(offsetX, offsetY);
                painter.setPen(boxPen);
                painter.setBrush(fillColor);
                painter.drawRoundedRect(adjustedBox, 3, 3);
            }
        }
    }
}

// -------------------------------------------------------------
// OcrResultDialog: Miuix 极简左右对比 OCR 与翻译窗口
// -------------------------------------------------------------
QString OcrResultDialog::normalizeEngineKey(const QString& engineName)
{
    if (engineName.contains("RapidOCR", Qt::CaseInsensitive)) {
        return "RapidOCR";
    }
    if (engineName.contains("Windows", Qt::CaseInsensitive)) {
        return "WindowsMedia";
    }
    return engineName;
}

OcrResultDialog::OcrResultDialog(QWidget* parent)
    : QDialog(parent)
{
    setWindowFlags(Qt::Window | Qt::WindowCloseButtonHint | Qt::WindowTitleHint | Qt::WindowMinMaxButtonsHint);
    setWindowTitle("文字识别与翻译");
    resize(1040, 660);
    setMinimumSize(840, 520);

    // 同步 Windows 原生标题栏深色样式
    ThemeManager::installDarkTitleBar(this);

    setupUi();
}

void OcrResultDialog::setupUi()
{
    auto* mainLayout = new QVBoxLayout(this);
    mainLayout->setContentsMargins(18, 16, 18, 16);
    mainLayout->setSpacing(12);

    // 核心分割器 (QSplitter)
    m_splitter = new QSplitter(Qt::Horizontal, this);
    m_splitter->setChildrenCollapsible(false);

    // ==========================================
    // 左侧面板：原图对照
    // ==========================================
    auto* leftContainer = new QWidget(this);
    auto* leftLayout = new QVBoxLayout(leftContainer);
    leftLayout->setContentsMargins(0, 0, 8, 0);
    leftLayout->setSpacing(8);

    auto* leftHeaderLayout = new QHBoxLayout();
    auto* leftTitle = new QLabel("原图", leftContainer);
    leftTitle->setObjectName("sectionTitle");
    leftHeaderLayout->addWidget(leftTitle, 0, Qt::AlignVCenter);
    leftHeaderLayout->addStretch();

    m_toggleBoxesBtn = new QPushButton("识别框", leftContainer);
    m_toggleBoxesBtn->setCheckable(true);
    m_toggleBoxesBtn->setChecked(true);
    m_toggleBoxesBtn->setCursor(Qt::PointingHandCursor);
    m_toggleBoxesBtn->setToolTip("显示或隐藏原图上的文字定位框");
    connect(m_toggleBoxesBtn, &QPushButton::toggled, this, [this](bool checked) {
        if (m_imagePreview) {
            m_imagePreview->setShowBoundingBoxes(checked);
        }
    });
    leftHeaderLayout->addWidget(m_toggleBoxesBtn);
    leftLayout->addLayout(leftHeaderLayout);

    m_imageScrollArea = new QScrollArea(leftContainer);
    m_imageScrollArea->setWidgetResizable(true);
    m_imageScrollArea->setAlignment(Qt::AlignCenter);
    m_imagePreview = new OcrImagePreviewWidget(m_imageScrollArea);
    m_imageScrollArea->setWidget(m_imagePreview);
    leftLayout->addWidget(m_imageScrollArea, 1);

    m_splitter->addWidget(leftContainer);

    // ==========================================
    // 右侧面板：识别文字与翻译
    // ==========================================
    auto* rightContainer = new QWidget(this);
    auto* rightLayout = new QVBoxLayout(rightContainer);
    rightLayout->setContentsMargins(8, 0, 0, 0);
    rightLayout->setSpacing(8);

    // 顶部 OCR 引擎控制与工具栏
    auto* rightHeaderLayout = new QHBoxLayout();
    rightHeaderLayout->setSpacing(8);

    auto* rightTitle = new QLabel("提取文字", rightContainer);
    rightTitle->setObjectName("sectionTitle");
    rightHeaderLayout->addWidget(rightTitle, 0, Qt::AlignVCenter);

    m_ocrEngineCombo = new QComboBox(rightContainer);
    m_ocrEngineCombo->setView(new QListView(m_ocrEngineCombo));
    installWheelGuard(m_ocrEngineCombo);
    m_ocrEngineCombo->setFixedWidth(180);
    refreshEngineComboState();

    connect(&PluginManager::instance(), &PluginManager::pluginsRefreshed, this, &OcrResultDialog::refreshEngineComboState);
    connect(&PluginManager::instance(), &PluginManager::pluginStatusChanged, this, [this](const QString&, PluginStatus, const QString&) {
        refreshEngineComboState();
    });

    connect(m_ocrEngineCombo, QOverload<int>::of(&QComboBox::currentIndexChanged), this, [this](int) {
        const QString selectedData = m_ocrEngineCombo->currentData().toString();
        if (selectedData == "RapidOCR_missing") {
            auto reply = QMessageBox::information(
                this,
                "提示",
                "RapidOCR 高精度离线文字识别引擎尚未安装。\n是否打开插件中心一键安装？",
                QMessageBox::Ok | QMessageBox::Cancel
            );
            if (reply == QMessageBox::Ok) {
                PluginMarketDialog::showSingleton();
            }
            const int winIdx = m_ocrEngineCombo->findData("WindowsMedia");
            if (winIdx >= 0) {
                m_ocrEngineCombo->setCurrentIndex(winIdx);
            }
            return;
        }

        if (m_image.isNull()) return;
        m_currentEngineType = selectedData;
        OcrManager::instance().setPreferredEngineType(selectedData);

        // 统一使用 selectedData 作为缓存 key，确保命中缓存秒切
        if (m_engineResultCache.contains(selectedData)) {
            setResult(m_engineResultCache[selectedData], selectedData);
            return;
        }

        m_textEdit->setPlainText("正在识别文字中...");
        QPointer<OcrResultDialog> guard(this);
        OcrManager::instance().recognizeWithEngine(selectedData, m_image.toImage(), m_image.devicePixelRatio(),
            [guard, selectedData](const OcrResult& res, const QString& /*engineName*/) {
                if (!guard) return;
                guard->setResult(res, selectedData);
            });
    });

    rightHeaderLayout->addWidget(m_ocrEngineCombo);
    rightHeaderLayout->addStretch();

    m_mergeBtn = new QPushButton("合并段落", rightContainer);
    m_mergeBtn->setCheckable(true);
    m_mergeBtn->setCursor(Qt::PointingHandCursor);
    m_mergeBtn->setToolTip("将断行拼接为完整自然段落");
    connect(m_mergeBtn, &QPushButton::toggled, this, [this](bool checked) {
        m_mergeParagraphs = checked;
        updateFormattedText();
    });
    rightHeaderLayout->addWidget(m_mergeBtn);

    m_removeSpacesBtn = new QPushButton("清除空格", rightContainer);
    m_removeSpacesBtn->setCheckable(true);
    m_removeSpacesBtn->setCursor(Qt::PointingHandCursor);
    m_removeSpacesBtn->setToolTip("消除汉字之间的多余空格");
    connect(m_removeSpacesBtn, &QPushButton::toggled, this, [this](bool checked) {
        m_removeExtraSpaces = checked;
        updateFormattedText();
    });
    rightHeaderLayout->addWidget(m_removeSpacesBtn);
    rightLayout->addLayout(rightHeaderLayout);

    // 提取文字输入框
    m_textEdit = new QPlainTextEdit(rightContainer);
    m_textEdit->setPlaceholderText("正在识别文字中，请稍候...");
    rightLayout->addWidget(m_textEdit, 1);

    // 下部：嵌入式「译文对照」面板
    setupTranslationPanel(rightLayout);

    m_splitter->addWidget(rightContainer);
    m_splitter->setSizes({480, 520});
    m_splitter->setStretchFactor(0, 1);
    m_splitter->setStretchFactor(1, 1);
    mainLayout->addWidget(m_splitter, 1);

    // ==========================================
    // 底部工具与状态栏
    // ==========================================
    auto* bottomLayout = new QHBoxLayout();
    bottomLayout->setSpacing(10);

    m_statusLabel = new QLabel("字数: 0  |  行数: 0", this);
    bottomLayout->addWidget(m_statusLabel);

    m_transElapsedLabel = new QLabel(this);
    bottomLayout->addWidget(m_transElapsedLabel);

    bottomLayout->addStretch();

    // 智能基金/理财上下文直达胶囊 (默认隐藏，命中特征时点亮)
    m_fundCapsuleBtn = new QPushButton(this);
    m_fundCapsuleBtn->setCursor(Qt::PointingHandCursor);
    m_fundCapsuleBtn->setFixedHeight(30);
    m_fundCapsuleBtn->setIconSize(QSize(14, 14));
    m_fundCapsuleBtn->hide();

    connect(m_fundCapsuleBtn, &QPushButton::clicked, this, [this]() {
        if (m_detectedFundCode.isEmpty()) return;
        QApplication::clipboard()->setText(m_detectedFundCode);

        const QString origText = m_fundCapsuleBtn->text();
        m_fundCopiedTemp = true;
        m_fundCapsuleBtn->setText(QString("已复制 %1，正在前往小站...").arg(m_detectedFundCode));
        refreshIcons();
        QTimer::singleShot(1800, this, [this, origText]() {
            m_fundCopiedTemp = false;
            if (m_fundCapsuleBtn) {
                m_fundCapsuleBtn->setText(origText);
                refreshIcons();
            }
        });

        const QString urlStr = QString("https://www.baidu.com/s?wd=%1%E5%9F%BA%E9%87%91").arg(m_detectedFundCode);
        QDesktopServices::openUrl(QUrl(urlStr));
    });
    bottomLayout->addWidget(m_fundCapsuleBtn);

    m_copyBtn = new QPushButton("复制原文", this);
    m_copyBtn->setCursor(Qt::PointingHandCursor);
    m_copyBtn->setFixedHeight(34);
    m_copyBtn->setIconSize(QSize(15, 15));
    connect(m_copyBtn, &QPushButton::clicked, this, [this]() {
        const QString text = m_textEdit->toPlainText();
        if (text.trimmed().isEmpty()) return;
        QApplication::clipboard()->setText(text);
        m_copyOrigTemp = true;
        m_copyBtn->setText("已复制");
        refreshIcons();
        QTimer::singleShot(1500, this, [this]() {
            m_copyOrigTemp = false;
            if (m_copyBtn) {
                m_copyBtn->setText("复制原文");
                refreshIcons();
            }
        });
    });
    bottomLayout->addWidget(m_copyBtn);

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

void OcrResultDialog::refreshIcons()
{
    const bool dark = ThemeManager::instance().isDarkMode();
    const qreal dpr = devicePixelRatioF();

    if (m_copyBtn) {
        m_copyBtn->setIcon(SvgIconHelper::createIcon(
            m_copyOrigTemp ? ":/icons/ui/ui_check.svg" : ":/icons/ui/ui_copy.svg",
            QSize(15, 15), QColor("#FFFFFF"), dpr));
    }
    if (m_copyTransBtn) {
        m_copyTransBtn->setIcon(SvgIconHelper::createIcon(
            m_copyTransTemp ? ":/icons/ui/ui_check.svg" : ":/icons/ui/ui_copy.svg",
            QSize(14, 14), QColor(dark ? "#F2F2F5" : "#1A1A1A"), dpr));
    }
    if (m_translateBtn) {
        m_translateBtn->setIcon(SvgIconHelper::createIcon(
            ":/icons/ui/ui_globe.svg", QSize(14, 14), QColor("#FFFFFF"), dpr));
    }
    if (m_fundCapsuleBtn) {
        m_fundCapsuleBtn->setIcon(SvgIconHelper::createIcon(
            m_fundCopiedTemp ? ":/icons/ui/ui_check.svg" : ":/icons/ui/ui_spark.svg",
            QSize(14, 14), QColor(dark ? "#7DB4FF" : "#1D66DB"), dpr));
    }
}

void OcrResultDialog::updateTransBadge()
{
    if (!m_transStatusBadge || !m_transModeCombo) return;
    const bool dark = ThemeManager::instance().isDarkMode();
    const bool offlineMode = (m_transModeCombo->currentData().toString() == "Offline");
    const bool isReady = TranslationPluginManager::instance().isOfflinePluginReady();

    if (offlineMode) {
        if (isReady) {
            m_transStatusBadge->setText("本地就绪");
            m_transStatusBadge->setStyleSheet(dark
                ? "font-size: 11px; color: #34C782; background-color: #133325; padding: 2px 8px; border-radius: 8px; font-weight: 600;"
                : "font-size: 11px; color: #1AAD6E; background-color: #E8F8F0; padding: 2px 8px; border-radius: 8px; font-weight: 600;");
            if (m_translationEdit && m_translationEdit->toPlainText().isEmpty()) {
                m_translationEdit->setPlaceholderText("点击上方【翻译】获取译文...");
            }
        } else {
            m_transStatusBadge->setText("未安装插件");
            m_transStatusBadge->setStyleSheet(dark
                ? "font-size: 11px; color: #F5A623; background-color: #362812; padding: 2px 8px; border-radius: 8px; font-weight: 600;"
                : "font-size: 11px; color: #E88B00; background-color: #FFF4E5; padding: 2px 8px; border-radius: 8px; font-weight: 600;");
            if (m_translationEdit && m_translationEdit->toPlainText().isEmpty()) {
                m_translationEdit->setPlaceholderText("未检测到离线神经翻译插件，请前往系统托盘【插件中心】安装。");
            }
        }
    } else {
        m_transStatusBadge->setText("国内通道");
        m_transStatusBadge->setStyleSheet(dark
            ? "font-size: 11px; color: #7DB4FF; background-color: #1A2B48; padding: 2px 8px; border-radius: 8px; font-weight: 600;"
            : "font-size: 11px; color: #1D66DB; background-color: #EBF3FF; padding: 2px 8px; border-radius: 8px; font-weight: 600;");
        if (m_translationEdit && m_translationEdit->toPlainText().isEmpty()) {
            m_translationEdit->setPlaceholderText("点击上方【翻译】获取译文...");
        }
    }
}

void OcrResultDialog::updateFundCapsuleStyle()
{
    if (!m_fundCapsuleBtn) return;
    const bool dark = ThemeManager::instance().isDarkMode();
    if (dark) {
        m_fundCapsuleBtn->setStyleSheet(
            "QPushButton { background-color: #1A2B48; color: #7DB4FF; border: none; border-radius: 15px; "
            "padding: 4px 12px; font-size: 12px; font-weight: 600; }"
            "QPushButton:hover { background-color: #243B63; color: #FFFFFF; }"
            "QPushButton:pressed { background-color: #2E4A7A; }");
    } else {
        m_fundCapsuleBtn->setStyleSheet(
            "QPushButton { background-color: #EBF3FF; color: #1D66DB; border: none; border-radius: 15px; "
            "padding: 4px 12px; font-size: 12px; font-weight: 600; }"
            "QPushButton:hover { background-color: #DCEAFF; }"
            "QPushButton:pressed { background-color: #C9DFFF; }");
    }
}

void OcrResultDialog::applyTheme()
{
    setStyleSheet(ThemeManager::instance().getOcrDialogStyle());
    const bool dark = ThemeManager::instance().isDarkMode();

    if (m_imageScrollArea) {
        m_imageScrollArea->setStyleSheet(
            dark ? "QScrollArea { background-color: #1C1C1E; border: 1px solid #2C2C30; border-radius: 16px; }"
                 : "QScrollArea { background-color: #FFFFFF; border: 1px solid #EAEAEF; border-radius: 16px; }");
        if (m_imageScrollArea->viewport()) {
            m_imageScrollArea->viewport()->setStyleSheet("background: transparent;");
        }
    }
    if (m_textEdit) {
        m_textEdit->setStyleSheet(
            dark ? QString("QPlainTextEdit { background-color: #1C1C1E; color: #F2F2F5; border: 1px solid #2C2C30; border-radius: 16px; "
                           "padding: 12px 14px; font-family: %1; font-size: 13px; line-height: 1.5; "
                           "selection-background-color: #1A2B48; selection-color: #7DB4FF; }"
                           "QPlainTextEdit:focus { border-color: #4C91FF; }").arg(kMiuixFont)
                 : QString("QPlainTextEdit { background-color: #FFFFFF; color: #1A1A1A; border: 1px solid #EAEAEF; border-radius: 16px; "
                           "padding: 12px 14px; font-family: %1; font-size: 13px; line-height: 1.5; "
                           "selection-background-color: #EBF3FF; selection-color: #1D66DB; }"
                           "QPlainTextEdit:focus { border-color: #3482FF; }").arg(kMiuixFont));
    }
    if (m_translationSection) {
        m_translationSection->setStyleSheet(
            dark ? "QWidget#transSection { background-color: #1C1C1E; border: 1px solid #2C2C30; border-radius: 16px; }"
                 : "QWidget#transSection { background-color: #FFFFFF; border: 1px solid #EAEAEF; border-radius: 16px; }");
    }
    if (m_translationEdit) {
        m_translationEdit->setStyleSheet(
            dark ? QString("QPlainTextEdit { background-color: #262629; color: #F2F2F5; border: 1px solid #2C2C30; border-radius: 10px; "
                           "padding: 8px 10px; font-family: %1; font-size: 13px; line-height: 1.5; "
                           "selection-background-color: #1A2B48; selection-color: #7DB4FF; }"
                           "QPlainTextEdit:focus { border-color: #4C91FF; }").arg(kMiuixFont)
                 : QString("QPlainTextEdit { background-color: #F7F7F7; color: #1A1A1A; border: 1px solid #EBEBEF; border-radius: 10px; "
                           "padding: 8px 10px; font-family: %1; font-size: 13px; line-height: 1.5; "
                           "selection-background-color: #EBF3FF; selection-color: #1D66DB; }"
                           "QPlainTextEdit:focus { border-color: #3482FF; background-color: #FFFFFF; }").arg(kMiuixFont));
    }
    if (m_copyBtn) {
        m_copyBtn->setStyleSheet(
            dark ? "QPushButton { background-color: #4C91FF; color: #FFFFFF; border: none; border-radius: 10px; padding: 6px 16px; font-size: 12px; font-weight: 600; }"
                   "QPushButton:hover { background-color: #3A82F6; }"
                   "QPushButton:pressed { background-color: #256CE0; }"
                 : "QPushButton { background-color: #3482FF; color: #FFFFFF; border: none; border-radius: 10px; padding: 6px 16px; font-size: 12px; font-weight: 600; }"
                   "QPushButton:hover { background-color: #2270F0; }"
                   "QPushButton:pressed { background-color: #185ED6; }");
    }
    if (m_translateBtn) {
        m_translateBtn->setStyleSheet(
            dark ? "QPushButton { background-color: #4C91FF; color: #FFFFFF; border: none; border-radius: 10px; padding: 4px 14px; font-size: 12px; font-weight: 600; }"
                   "QPushButton:hover { background-color: #3A82F6; }"
                   "QPushButton:pressed { background-color: #256CE0; }"
                   "QPushButton:disabled { background-color: #262629; color: #8E8E98; }"
                 : "QPushButton { background-color: #3482FF; color: #FFFFFF; border: none; border-radius: 10px; padding: 4px 14px; font-size: 12px; font-weight: 600; }"
                   "QPushButton:hover { background-color: #2270F0; }"
                   "QPushButton:pressed { background-color: #185ED6; }"
                   "QPushButton:disabled { background-color: #F0F0F3; color: #737373; }");
    }
    if (m_statusLabel) {
        m_statusLabel->setStyleSheet(
            QString("color: %1; font-size: 12px; font-weight: 400;").arg(dark ? "#A0A0A8" : "#666666"));
    }
    if (m_transElapsedLabel) {
        m_transElapsedLabel->setStyleSheet(
            QString("color: %1; font-size: 11px; font-weight: 400; margin-left: 8px;").arg(dark ? "#8E8E98" : "#737373"));
    }
    if (m_imagePreview) {
        m_imagePreview->update();
    }

    updateTransBadge();
    updateFundCapsuleStyle();
    refreshIcons();
}

void OcrResultDialog::refreshEngineComboState()
{
    if (!m_ocrEngineCombo) return;
    QSignalBlocker blocker(m_ocrEngineCombo);
    m_ocrEngineCombo->clear();

    const bool rapidOk = OcrManager::instance().isRapidOcrReady();
    if (rapidOk) {
        m_ocrEngineCombo->addItem("RapidOCR (离线)", "RapidOCR");
    } else {
        m_ocrEngineCombo->addItem("RapidOCR (未安装)", "RapidOCR_missing");
    }
    m_ocrEngineCombo->addItem("Windows 原生", "WindowsMedia");

    const int curIdx = m_ocrEngineCombo->findData(m_currentEngineType);
    if (curIdx >= 0) {
        m_ocrEngineCombo->setCurrentIndex(curIdx);
    } else {
        m_ocrEngineCombo->setCurrentIndex(rapidOk ? 0 : 1);
    }
}

void OcrResultDialog::setupTranslationPanel(QVBoxLayout* rightLayout)
{
    m_translationSection = new QWidget(this);
    m_translationSection->setObjectName("transSection");
    m_translationSection->setAttribute(Qt::WA_StyledBackground, true);

    auto* transLayout = new QVBoxLayout(m_translationSection);
    transLayout->setContentsMargins(14, 12, 14, 12);
    transLayout->setSpacing(8);

    // 翻译顶部控制栏
    auto* barLayout = new QHBoxLayout();
    barLayout->setSpacing(8);

    auto* transTitle = new QLabel("译文", m_translationSection);
    transTitle->setObjectName("sectionTitle");
    barLayout->addWidget(transTitle, 0, Qt::AlignVCenter);

    m_transModeCombo = new QComboBox(m_translationSection);
    m_transModeCombo->setView(new QListView(m_transModeCombo));
    installWheelGuard(m_transModeCombo);
    m_transModeCombo->setFixedWidth(180);
    m_transModeCombo->addItem("在线直连 (国内高速)", "Online");
    m_transModeCombo->addItem("离线插件 (纯本地)", "Offline");

    const QString pref = TranslationPluginManager::instance().preferredEnginePreference();
    const bool isOfflineInstalled = TranslationPluginManager::instance().isOfflinePluginReady();
    if (pref == "Offline" && isOfflineInstalled) {
        m_transModeCombo->setCurrentIndex(1);
    } else {
        m_transModeCombo->setCurrentIndex(0);
    }

    m_transStatusBadge = new QLabel(m_translationSection);

    connect(m_transModeCombo, QOverload<int>::of(&QComboBox::currentIndexChanged), this, [this](int) {
        const QString mode = m_transModeCombo->currentData().toString();
        if (mode == "Offline") {
            if (!TranslationPluginManager::instance().isOfflinePluginReady()) {
                auto reply = QMessageBox::information(
                    this,
                    "提示",
                    "尚未安装离线翻译插件。\n是否打开插件中心一键安装？",
                    QMessageBox::Ok | QMessageBox::Cancel
                );
                if (reply == QMessageBox::Ok) {
                    PluginMarketDialog::showSingleton();
                }
            }
            TranslationPluginManager::instance().setPreferredEnginePreference("Offline");
        } else {
            TranslationPluginManager::instance().setPreferredEnginePreference("Online");
        }
        updateTransBadge();
        triggerTranslation();
    });

    connect(&TranslationPluginManager::instance(), &TranslationPluginManager::engineChanged, this, [this](const QString&, bool) {
        updateTransBadge();
    });

    barLayout->addWidget(m_transModeCombo);
    barLayout->addWidget(m_transStatusBadge, 0, Qt::AlignVCenter);
    barLayout->addStretch();

    m_langPairCombo = new QComboBox(m_translationSection);
    m_langPairCombo->setView(new QListView(m_langPairCombo));
    installWheelGuard(m_langPairCombo);
    m_langPairCombo->addItem("中文 ➔ 英语", "zh:en");
    m_langPairCombo->addItem("英语 ➔ 中文", "en:zh");
    m_langPairCombo->addItem("自动 ➔ 中文", "auto:zh");
    m_langPairCombo->addItem("自动 ➔ 英语", "auto:en");
    m_langPairCombo->addItem("中文 ➔ 日语", "zh:ja");
    m_langPairCombo->addItem("日语 ➔ 中文", "ja:zh");
    m_langPairCombo->addItem("中文 ➔ 韩语", "zh:ko");
    m_langPairCombo->addItem("韩语 ➔ 中文", "ko:zh");
    m_langPairCombo->addItem("中文 ➔ 俄语", "zh:ru");
    m_langPairCombo->addItem("俄语 ➔ 中文", "ru:zh");
    m_langPairCombo->addItem("中文 ➔ 法语", "zh:fr");
    m_langPairCombo->addItem("法语 ➔ 中文", "fr:zh");
    m_langPairCombo->addItem("中文 ➔ 德语", "zh:de");
    m_langPairCombo->addItem("德语 ➔ 中文", "de:zh");
    m_langPairCombo->setFixedWidth(130);

    connect(m_langPairCombo, QOverload<int>::of(&QComboBox::currentIndexChanged), this, [this](int) {
        triggerTranslation();
    });
    barLayout->addWidget(m_langPairCombo);

    m_translateBtn = new QPushButton("翻译", m_translationSection);
    m_translateBtn->setCursor(Qt::PointingHandCursor);
    m_translateBtn->setFixedHeight(32);
    m_translateBtn->setIconSize(QSize(14, 14));
    connect(m_translateBtn, &QPushButton::clicked, this, &OcrResultDialog::triggerTranslation);
    barLayout->addWidget(m_translateBtn);

    m_copyTransBtn = new QPushButton("复制译文", m_translationSection);
    m_copyTransBtn->setCursor(Qt::PointingHandCursor);
    m_copyTransBtn->setFixedHeight(32);
    m_copyTransBtn->setIconSize(QSize(14, 14));
    m_copyTransBtn->setToolTip("复制当前翻译结果");
    connect(m_copyTransBtn, &QPushButton::clicked, this, [this]() {
        if (!m_translationEdit) return;
        const QString text = m_translationEdit->toPlainText().trimmed();
        if (text.isEmpty()) return;
        QApplication::clipboard()->setText(text);
        m_copyTransTemp = true;
        m_copyTransBtn->setText("已复制");
        refreshIcons();
        QTimer::singleShot(1500, this, [this]() {
            m_copyTransTemp = false;
            if (m_copyTransBtn) {
                m_copyTransBtn->setText("复制译文");
                refreshIcons();
            }
        });
    });
    barLayout->addWidget(m_copyTransBtn);

    transLayout->addLayout(barLayout);

    m_translationEdit = new QPlainTextEdit(m_translationSection);
    m_translationEdit->setPlaceholderText("点击上方【翻译】获取译文...");
    m_translationEdit->setMaximumHeight(140);
    transLayout->addWidget(m_translationEdit);

    rightLayout->addWidget(m_translationSection);
}

void OcrResultDialog::setImage(const QPixmap& pixmap)
{
    m_image = pixmap;
    m_engineResultCache.clear();
    if (m_imagePreview) {
        m_imagePreview->setImage(pixmap);
    }
}

void OcrResultDialog::setResult(const OcrResult& result, const QString& engineName)
{
    const QString cacheKey = normalizeEngineKey(engineName.isEmpty() ? m_currentEngineType : engineName);
    m_result = result;
    if (!cacheKey.isEmpty()) {
        m_currentEngineType = cacheKey;
        refreshEngineComboState();
    }
    if (result.success && !cacheKey.isEmpty()) {
        m_engineResultCache[cacheKey] = result;
    }
    if (m_imagePreview) {
        m_imagePreview->setResult(result);
    }

    if (!result.success) {
        m_textEdit->setPlainText(QString("识别提示: %1").arg(result.errorMessage));
        m_statusLabel->setText("识别异常");
        return;
    }

    updateFormattedText();
    autoDetectSourceLanguage();
}

void OcrResultDialog::updateFormattedText()
{
    const QString formatted = processText(m_mergeParagraphs, m_removeExtraSpaces);
    m_textEdit->setPlainText(formatted);

    const int charCount = formatted.length();
    const int lineCount = formatted.isEmpty() ? 0 : formatted.split('\n').size();
    m_statusLabel->setText(QString("字数: %1  |  行数: %2").arg(charCount).arg(lineCount));

    updateFundCapsule(formatted);
}

QString OcrResultDialog::processText(bool mergeParagraphs, bool removeExtraSpaces)
{
    if (!m_result.success || m_result.lines.isEmpty()) {
        return QString();
    }

    QStringList rawLines;
    for (const auto& line : m_result.lines) {
        if (!line.text.trimmed().isEmpty()) {
            rawLines.append(line.text.trimmed());
        }
    }

    if (mergeParagraphs) {
        QString merged;
        for (const auto& line : rawLines) {
            if (merged.isEmpty()) {
                merged = line;
            } else {
                const QChar lastChar = merged.back();
                if (lastChar == '.' || lastChar == '?' || lastChar == '!' ||
                    lastChar == QChar(0x3002) || lastChar == QChar(0xFF01) || lastChar == QChar(0xFF1F)) {
                    merged += "\n" + line;
                } else {
                    const bool isChinese = (lastChar.unicode() >= 0x4E00 && lastChar.unicode() <= 0x9FA5);
                    const QChar firstChar = line.front();
                    const bool nextIsChinese = (firstChar.unicode() >= 0x4E00 && firstChar.unicode() <= 0x9FA5);

                    if (isChinese && nextIsChinese) {
                        merged += line;
                    } else {
                        merged += " " + line;
                    }
                }
            }
        }
        rawLines = merged.split('\n');
    }

    QString resultText = rawLines.join('\n');

    if (removeExtraSpaces) {
        static QRegularExpression zhSpaceZh("([\\x{4e00}-\\x{9fa5}])\\s+([\\x{4e00}-\\x{9fa5}])");
        resultText.replace(zhSpaceZh, "\\1\\2");
        static QRegularExpression multiSpaces("[ \\t]{2,}");
        resultText.replace(multiSpaces, " ");
    }

    return resultText;
}

void OcrResultDialog::triggerTranslation()
{
    if (m_isTranslating) {
        return;
    }

    // 以编辑区当前文本为准：用户修正 OCR 错字后再翻译，不能被原始识别结果覆盖
    QString textToTranslate = m_textEdit ? m_textEdit->toPlainText().trimmed() : QString();
    if (textToTranslate.isEmpty()) {
        textToTranslate = processText(m_mergeParagraphs, m_removeExtraSpaces).trimmed();
    }
    if (textToTranslate.isEmpty()) {
        if (m_translationEdit) m_translationEdit->setPlainText("没有可供翻译的文本内容");
        return;
    }

    m_isTranslating = true;

    const QString langPairData = m_langPairCombo ? m_langPairCombo->currentData().toString() : "zh:en";
    const QStringList parts = langPairData.split(':');
    const QString srcLang = parts.value(0, "auto");
    const QString targetLang = parts.value(1, "zh");
    const QString mode = m_transModeCombo ? m_transModeCombo->currentData().toString() : "Online";

    if (m_translationEdit) {
        m_translationEdit->setPlainText("正在翻译中...");
    }
    if (m_translateBtn) {
        m_translateBtn->setEnabled(false);
    }

    QPointer<OcrResultDialog> guard(this);
    auto handleResult = [guard](const TranslationResult& res) {
        if (!guard) return;
        guard->m_isTranslating = false;
        if (guard->m_translateBtn) guard->m_translateBtn->setEnabled(true);
        if (!guard->m_translationEdit) return;

        if (res.success) {
            guard->m_translationEdit->setPlainText(res.translatedText);
            if (guard->m_transStatusBadge) {
                const QString badgeText = (res.engineType == TranslationEngineType::OfflinePlugin) ? "本地就绪" : "国内通道";
                guard->m_transStatusBadge->setText(badgeText);
                guard->updateTransBadge();
            }
            if (guard->m_transElapsedLabel) {
                guard->m_transElapsedLabel->setText(QString("翻译用时: %1ms (%2)")
                    .arg(res.elapsedMs)
                    .arg(res.engineType == TranslationEngineType::OfflinePlugin ? "离线" : "在线"));
            }
        } else {
            guard->m_translationEdit->setPlainText("翻译失败: " + res.errorMessage);
            if (guard->m_transElapsedLabel) {
                guard->m_transElapsedLabel->setText("");
            }
        }
    };

    if (mode == "Online") {
        TranslationPluginManager::instance().onlineTranslator()->translateAsync(textToTranslate, srcLang, targetLang, handleResult);
    } else {
        if (!TranslationPluginManager::instance().isOfflinePluginReady()) {
            m_isTranslating = false;
            if (m_translateBtn) m_translateBtn->setEnabled(true);
            if (m_translationEdit) {
                m_translationEdit->setPlaceholderText("未检测到离线神经翻译插件，请前往系统托盘【插件中心】安装。");
            }
            return;
        }
        TranslationPluginManager::instance().offlineTranslator()->translateAsync(textToTranslate, srcLang, targetLang, handleResult);
    }
}

void OcrResultDialog::autoDetectSourceLanguage()
{
    if (!m_textEdit || !m_langPairCombo) return;
    const QString sample = m_textEdit->toPlainText();
    const QString detected = TranslationPluginManager::detectLanguageHeuristic(sample);

    int targetIdx = -1;
    if (detected == "zh") {
        targetIdx = m_langPairCombo->findData("zh:en");
    } else if (detected == "en") {
        targetIdx = m_langPairCombo->findData("en:zh");
    } else if (detected == "ja") {
        targetIdx = m_langPairCombo->findData("ja:zh");
    } else if (detected == "ko") {
        targetIdx = m_langPairCombo->findData("ko:zh");
    } else {
        targetIdx = m_langPairCombo->findData("auto:zh");
    }

    if (targetIdx >= 0 && m_langPairCombo->currentIndex() != targetIdx) {
        m_langPairCombo->setCurrentIndex(targetIdx);
    } else {
        triggerTranslation();
    }
}

void OcrResultDialog::updateFundCapsule(const QString& text)
{
    if (!m_fundCapsuleBtn) return;

    const FundSniffResult res = FundSniffer::sniff(text);
    if (res.matched && !res.code.isEmpty()) {
        m_detectedFundCode = res.code;
        QString labelText;
        if (!res.name.isEmpty()) {
            labelText = QString("发现基金: %1 (%2) · 查看实时估值").arg(res.code, res.name);
        } else {
            labelText = QString("发现基金代码: %1 · 查看实时估值").arg(res.code);
        }
        m_fundCapsuleBtn->setText(labelText);
        m_fundCapsuleBtn->setToolTip(QString("点击一键复制基金代码【%1】并前往实时估值小站").arg(res.code));
        updateFundCapsuleStyle();
        refreshIcons();
        m_fundCapsuleBtn->show();
    } else {
        m_detectedFundCode.clear();
        m_fundCapsuleBtn->hide();
    }
}
