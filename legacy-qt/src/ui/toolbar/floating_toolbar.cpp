#include "floating_toolbar.h"
#include "../common/svg_icon_helper.h"
#include "../../core/hotkey_config.h"
#include "../../core/theme_manager.h"
#include <QColorDialog>
#include <QEnterEvent>
#include <QEvent>
#include <QPaintEvent>
#include <QPainter>
#include <QRectF>
#include <algorithm>
#include <cmath>

namespace {

enum class ButtonAccent {
    Normal,
    Cancel,
    Confirm
};

/**
 * @brief 高清 SVG 工具栏图标按钮 (无需 Q_OBJECT，避免增量编译遗漏 MOC)
 *
 * 直接在 paintEvent 中按窗口实时 DPR 与按钮交互态 (Normal/Hover/Pressed/Active)
 * 进行 1:1 物理像素绘制，彻底解决 QGraphicsDropShadowEffect 糊边及
 * QPushButton hover 态不切换 QIcon::Active 导致的浅色模式对比度失效问题。
 */
class ToolbarIconButton : public QPushButton
{
public:
    ToolbarIconButton(const QString& iconPath, const QSize& btnSize, const QSize& iconSize,
                      ButtonAccent accent = ButtonAccent::Normal, QWidget* parent = nullptr)
        : QPushButton(parent)
        , m_iconPath(iconPath)
        , m_iconSize(iconSize)
        , m_accent(accent)
    {
        setFocusPolicy(Qt::NoFocus);
        setCursor(Qt::PointingHandCursor);
        setFixedSize(btnSize);
        setAttribute(Qt::WA_Hover, true);
    }

    void setDarkMode(bool isDark)
    {
        if (m_isDark != isDark) {
            m_isDark = isDark;
            update();
        }
    }

    void setActive(bool active)
    {
        if (m_isActive != active) {
            m_isActive = active;
            update();
        }
    }

    void setCustomDotColor(const QColor& color)
    {
        m_customDotColor = color;
        update();
    }

protected:
    void enterEvent(QEnterEvent* event) override
    {
        m_isHovered = true;
        update();
        QPushButton::enterEvent(event);
    }

    void leaveEvent(QEvent* event) override
    {
        m_isHovered = false;
        update();
        QPushButton::leaveEvent(event);
    }

    void paintEvent(QPaintEvent* /*event*/) override
    {
        QPainter painter(this);
        painter.setRenderHint(QPainter::Antialiasing, true);

        QColor bg;
        QColor border;
        QColor iconColor;

        const bool pressed = isDown();
        if (m_accent == ButtonAccent::Cancel) {
            if (pressed) {
                bg = m_isDark ? QColor(QStringLiteral("#D94440")) : QColor(QStringLiteral("#C62828"));
                border = Qt::transparent;
                iconColor = Qt::white;
            } else if (m_isHovered) {
                bg = m_isDark ? QColor(QStringLiteral("#F25C58")) : QColor(QStringLiteral("#E53935"));
                border = Qt::transparent;
                iconColor = Qt::white;
            } else if (m_isDark) {
                bg = QColor(QStringLiteral("#3A1B1C"));
                border = Qt::transparent;
                iconColor = QColor(QStringLiteral("#F25C58"));
            } else {
                bg = QColor(QStringLiteral("#FDECEC"));
                border = Qt::transparent;
                iconColor = QColor(QStringLiteral("#E53935"));
            }
        } else if (m_accent == ButtonAccent::Confirm) {
            if (pressed) {
                bg = m_isDark ? QColor(QStringLiteral("#27A86C")) : QColor(QStringLiteral("#138A56"));
                border = Qt::transparent;
                iconColor = Qt::white;
            } else if (m_isHovered) {
                bg = m_isDark ? QColor(QStringLiteral("#34C782")) : QColor(QStringLiteral("#1AAD6E"));
                border = Qt::transparent;
                iconColor = Qt::white;
            } else if (m_isDark) {
                bg = QColor(QStringLiteral("#133325"));
                border = Qt::transparent;
                iconColor = QColor(QStringLiteral("#34C782"));
            } else {
                bg = QColor(QStringLiteral("#E8F8F0"));
                border = Qt::transparent;
                iconColor = QColor(QStringLiteral("#1AAD6E"));
            }
        } else {
            if (m_isActive) {
                bg = m_isDark ? QColor(QStringLiteral("#4C91FF")) : QColor(QStringLiteral("#3482FF"));
                border = Qt::transparent;
                iconColor = Qt::white;
            } else if (pressed) {
                bg = m_isDark ? QColor(QStringLiteral("#256CE0")) : QColor(QStringLiteral("#185ED6"));
                border = Qt::transparent;
                iconColor = Qt::white;
            } else if (m_isHovered) {
                bg = m_isDark ? QColor(QStringLiteral("#2C2C32")) : QColor(QStringLiteral("#F0F0F3"));
                border = Qt::transparent;
                iconColor = m_isDark ? QColor(QStringLiteral("#7DB4FF")) : QColor(QStringLiteral("#1D66DB"));
            } else if (m_isDark) {
                bg = Qt::transparent;
                border = Qt::transparent;
                iconColor = QColor(QStringLiteral("#E4E4EA"));
            } else {
                bg = Qt::transparent;
                border = Qt::transparent;
                iconColor = QColor(QStringLiteral("#333338"));
            }
        }

        // 同心圆角绘制 (面板 12px，按钮 8px；紧凑次行按高度等比收敛至 6px)
        const qreal btnRadius = (height() >= 28) ? 8.0 : 6.0;
        const QRectF btnRect = QRectF(rect()).adjusted(0.5, 0.5, -0.5, -0.5);
        if (border.alpha() > 0) {
            painter.setPen(QPen(border, 1.0));
        } else {
            painter.setPen(Qt::NoPen);
        }
        painter.setBrush(bg);
        painter.drawRoundedRect(btnRect, btnRadius, btnRadius);

        // 按窗口实时 DPR 进行 1:1 物理像素光栅化绘制
        const qreal dpr = qMax(qreal(1.0), devicePixelRatioF());
        const QPixmap iconPix = SvgIconHelper::renderPixmap(m_iconPath, m_iconSize, iconColor, dpr);
        const int drawX = (width() - m_iconSize.width()) / 2;
        const int drawY = (height() - m_iconSize.height()) / 2;
        painter.drawPixmap(QPoint(drawX, drawY), iconPix);

        // 自定义拾色按钮右下角叠加当前颜色提示圆点 (可选状态反馈)
        if (m_customDotColor.isValid()) {
            painter.setPen(QPen(m_isDark ? QColor(QStringLiteral("#1C1C1E")) : Qt::white, 1.0));
            painter.setBrush(m_customDotColor);
            painter.drawEllipse(QRectF(width() - 7.5, height() - 7.5, 5.0, 5.0));
        }
    }

private:
    QString m_iconPath;
    QSize m_iconSize;
    ButtonAccent m_accent = ButtonAccent::Normal;
    bool m_isDark = true;
    bool m_isActive = false;
    bool m_isHovered = false;
    QColor m_customDotColor;
};

constexpr const char* kColorPresetHexes[8] = {
    "#eb1e1e", "#ff8800", "#fadb14", "#52c41a",
    "#1677ff", "#722ed1", "#ffffff", "#141414"
};

} // namespace

FloatingToolbar::FloatingToolbar(QWidget* parent)
    : QWidget(parent)
{
    setWindowFlags(Qt::SubWindow | Qt::FramelessWindowHint);
    setAttribute(Qt::WA_ShowWithoutActivating, true);
    setAttribute(Qt::WA_TranslucentBackground, true);
    setFocusPolicy(Qt::NoFocus);

    m_mainLayout = new QVBoxLayout(this);
    m_mainLayout->setContentsMargins(SHADOW_MARGIN + PADDING, SHADOW_MARGIN + PADDING,
                                     SHADOW_MARGIN + PADDING, SHADOW_MARGIN + PADDING);
    m_mainLayout->setSpacing(4);

    // 第一行：主要工具按钮 (全部采用 20x20 像素对齐高清 SVG)
    auto* toolsWidget = new QWidget(this);
    toolsWidget->setAttribute(Qt::WA_TranslucentBackground, true);
    m_toolsLayout = new QHBoxLayout(toolsWidget);
    m_toolsLayout->setContentsMargins(0, 0, 0, 0);
    m_toolsLayout->setSpacing(3);

    // 分组 1：标注工具
    createToolBtn(QStringLiteral(":/icons/toolbar/tool_rect.svg"), "矩形标注", ToolAction::Rect);
    createToolBtn(QStringLiteral(":/icons/toolbar/tool_arrow.svg"), "箭头标注", ToolAction::Arrow);
    createToolBtn(QStringLiteral(":/icons/toolbar/tool_pencil.svg"), "自由画笔", ToolAction::Pencil);
    createToolBtn(QStringLiteral(":/icons/toolbar/tool_text.svg"), "文字标注", ToolAction::Text);
    createToolBtn(QStringLiteral(":/icons/toolbar/tool_mosaic.svg"), "马赛克遮罩", ToolAction::Mosaic);
    createToolBtn(QStringLiteral(":/icons/toolbar/tool_char_edit.svg"), "单字修改", ToolAction::CharEdit);

    m_toolsLayout->addWidget(createGroupSeparator(toolsWidget));

    // 分组 2：智能识别与录制
    createToolBtn(QStringLiteral(":/icons/toolbar/tool_ocr.svg"), "提取图中文字", ToolAction::Ocr);
    createToolBtn(QStringLiteral(":/icons/toolbar/tool_formula.svg"), "数学公式识别 (LaTeX/Word/Markdown)", ToolAction::FormulaOcr);
    createToolBtn(QStringLiteral(":/icons/toolbar/tool_scroll_capture.svg"), "长截图 (滚轮辅助滚动)", ToolAction::ScrollCapture);
    createToolBtn(QStringLiteral(":/icons/toolbar/tool_gif.svg"), "GIF 动态录屏 (插件)", ToolAction::GifRecord);

    m_toolsLayout->addWidget(createGroupSeparator(toolsWidget));

    // 分组 3：操作与确认
    createToolBtn(QStringLiteral(":/icons/toolbar/tool_undo.svg"), "撤销上一步", ToolAction::Undo);
    createToolBtn(QStringLiteral(":/icons/toolbar/tool_pin.svg"), "贴图置顶", ToolAction::Pin);
    createToolBtn(QStringLiteral(":/icons/toolbar/tool_save.svg"), "保存到文件", ToolAction::Save);
    createToolBtn(QStringLiteral(":/icons/toolbar/tool_cancel.svg"), "取消截屏", ToolAction::Cancel);
    createToolBtn(QStringLiteral(":/icons/toolbar/tool_confirm.svg"), "完成并复制到剪贴板", ToolAction::Confirm);

    m_mainLayout->addWidget(toolsWidget);

    // 第二行：调色板挂件 (仅在激活矩形/箭头/画笔/文字等标注工具时展开)
    setupColorPalette();
    m_mainLayout->addWidget(m_colorBarWidget);

    refreshTooltips();
    updateThemeStyle();
    connect(&HotkeyConfig::instance(), &HotkeyConfig::configChanged, this, &FloatingToolbar::refreshTooltips);
    connect(&ThemeManager::instance(), &ThemeManager::themeChanged, this, &FloatingToolbar::updateThemeStyle);

    adjustSize();
}

void FloatingToolbar::paintEvent(QPaintEvent* /*event*/)
{
    QPainter painter(this);
    painter.setRenderHint(QPainter::Antialiasing, true);

    const QRect panelRect = rect().adjusted(SHADOW_MARGIN, SHADOW_MARGIN, -SHADOW_MARGIN, -SHADOW_MARGIN);
    if (panelRect.isEmpty()) return;

    const bool isDark = ThemeManager::instance().isDarkMode();

    // 1. 自绘柔和 Miuix 悬浮阴影 (替代 QGraphicsDropShadowEffect，避免离屏光栅化发糊)
    const double baseAlpha = isDark ? 28.0 : 16.0;
    for (int r = SHADOW_MARGIN; r >= 1; --r) {
        const double ratio = 1.0 - (static_cast<double>(r) / SHADOW_MARGIN);
        const int alpha = static_cast<int>(baseAlpha * ratio * ratio);
        if (alpha > 0) {
            const QRectF shadowRect = QRectF(panelRect).adjusted(-r, -r + 1.5, r, r + 1.5);
            painter.setPen(Qt::NoPen);
            painter.setBrush(QColor(0, 0, 0, alpha));
            painter.drawRoundedRect(shadowRect, 12.0 + r * 0.5, 12.0 + r * 0.5);
        }
    }

    // 2. 绘制精确半像素对齐的 Miuix 12px 圆角底板
    const QColor bgColor = isDark ? QColor(QStringLiteral("#1C1C1E")) : QColor(QStringLiteral("#FFFFFF"));
    const QColor borderColor = isDark ? QColor(QStringLiteral("#2E2E34")) : QColor(QStringLiteral("#E5E5EA"));
    painter.setPen(QPen(borderColor, 1.0));
    painter.setBrush(bgColor);
    painter.drawRoundedRect(QRectF(panelRect).adjusted(0.5, 0.5, -0.5, -0.5), 12.0, 12.0);
}

QFrame* FloatingToolbar::createGroupSeparator(QWidget* parent)
{
    auto* sep = new QFrame(parent);
    sep->setFrameShape(QFrame::NoFrame);
    sep->setFixedSize(1, 18);
    m_groupSeparators.append(sep);
    return sep;
}

void FloatingToolbar::setupColorPalette()
{
    m_colorBarWidget = new QWidget(this);
    m_colorBarWidget->setAttribute(Qt::WA_TranslucentBackground, true);
    m_colorsLayout = new QHBoxLayout(m_colorBarWidget);
    m_colorsLayout->setContentsMargins(2, 2, 2, 2);
    m_colorsLayout->setSpacing(4);

    // 1. 线条粗细与文字大小三档选择 (16x16 像素对齐 SVG 圆点)
    const struct { const char* iconPath; const char* tip; int stroke; int font; } thicknessPresets[] = {
        {":/icons/toolbar/tool_stroke_thin.svg", "细线条 / 小字号 (2px, 13pt)", 2, 13},
        {":/icons/toolbar/tool_stroke_medium.svg", "中等线条 / 中字号 (4px, 17pt)", 4, 17},
        {":/icons/toolbar/tool_stroke_thick.svg", "粗线条 / 大字号 (7px, 24pt)", 7, 24}
    };

    for (const auto& t : thicknessPresets) {
        auto* btn = new ToolbarIconButton(QString::fromLatin1(t.iconPath),
                                          QSize(20, 20), QSize(16, 16),
                                          ButtonAccent::Normal, m_colorBarWidget);
        btn->setToolTip(QString::fromUtf8(t.tip));
        btn->setAccessibleName(QString::fromUtf8(t.tip));
        m_thicknessBtns.append(btn);

        const int stroke = t.stroke;
        const int fontSize = t.font;
        connect(btn, &QPushButton::clicked, this, [this, btn, stroke, fontSize]() {
            updateActiveThicknessButton(btn, stroke, fontSize);
        });

        m_colorsLayout->addWidget(btn);
    }

    // 细微垂直分隔线
    m_colorSeparator = new QFrame(m_colorBarWidget);
    m_colorSeparator->setFrameShape(QFrame::NoFrame);
    m_colorSeparator->setFixedSize(1, 16);
    m_colorsLayout->addWidget(m_colorSeparator);

    // 2. 常用高频颜色预设 (Snipaste / PixPin 风格色谱)
    const char* colorNames[8] = {
        "鲜红", "橙色", "亮黄", "翠绿", "天蓝", "紫色", "纯白", "纯黑"
    };

    for (int i = 0; i < 8; ++i) {
        const QColor col(QString::fromLatin1(kColorPresetHexes[i]));
        auto* btn = new QPushButton(m_colorBarWidget);
        btn->setToolTip(QString("选择%1色").arg(QString::fromUtf8(colorNames[i])));
        btn->setAccessibleName(QString("选择%1色").arg(QString::fromUtf8(colorNames[i])));
        btn->setCursor(Qt::PointingHandCursor);
        btn->setFocusPolicy(Qt::NoFocus);
        btn->setFixedSize(18, 18);

        m_colorBtns.append(btn);

        connect(btn, &QPushButton::clicked, this, [this, btn, col]() {
            updateActiveColorButton(btn, col);
        });

        m_colorsLayout->addWidget(btn);
    }

    // 3. 自定义拾色盘按钮 (SVG 调色板图标)
    auto* customBtn = new ToolbarIconButton(QStringLiteral(":/icons/toolbar/tool_palette.svg"),
                                            QSize(24, 20), QSize(16, 16),
                                            ButtonAccent::Normal, m_colorBarWidget);
    customBtn->setToolTip("自定义取色盘...");
    customBtn->setAccessibleName("自定义取色盘");
    m_customColorBtn = customBtn;

    connect(customBtn, &QPushButton::clicked, this, [this, customBtn]() {
        const QColor chosen = QColorDialog::getColor(m_currentColor, this, "选择标注颜色");
        if (chosen.isValid()) {
            updateActiveColorButton(customBtn, chosen);
        }
    });

    m_colorsLayout->addWidget(customBtn);
    m_colorsLayout->addStretch();

    // 默认激活“中”档与鲜红色
    if (m_thicknessBtns.size() >= 2) {
        updateActiveThicknessButton(m_thicknessBtns[1], 4, 17);
    }
    if (!m_colorBtns.isEmpty()) {
        updateActiveColorButton(m_colorBtns[0], QColor(QString::fromLatin1(kColorPresetHexes[0])));
    }

    // 默认隐藏颜色行，点击绘图工具后再展现
    m_colorBarWidget->hide();
}

void FloatingToolbar::updateActiveThicknessButton(QPushButton* activeBtn, int strokeWidth, int fontSize)
{
    m_currentStrokeWidth = strokeWidth;
    m_currentFontSize = fontSize;
    m_activeThicknessBtn = activeBtn;

    const bool isDark = ThemeManager::instance().isDarkMode();
    for (auto* btn : m_thicknessBtns) {
        auto* iconBtn = static_cast<ToolbarIconButton*>(btn);
        iconBtn->setDarkMode(isDark);
        iconBtn->setActive(btn == activeBtn);
    }

    emit thicknessSelected(m_currentStrokeWidth, m_currentFontSize);
}

void FloatingToolbar::updateActiveColorButton(QPushButton* activeBtn, const QColor& color)
{
    m_currentColor = color;
    m_activeColorBtn = activeBtn;

    const bool isDark = ThemeManager::instance().isDarkMode();
    const QString selectedRing = isDark ? QStringLiteral("#4C91FF") : QStringLiteral("#3482FF");
    const QString normalBorder = isDark ? QStringLiteral("rgba(255, 255, 255, 45)") : QStringLiteral("rgba(26, 26, 26, 40)");
    const QString hoverBorder = isDark ? QStringLiteral("#7DB4FF") : QStringLiteral("#1D66DB");

    for (int i = 0; i < m_colorBtns.size(); ++i) {
        auto* btn = m_colorBtns[i];
        const QString baseHex = QString::fromLatin1(kColorPresetHexes[i]);

        if (btn == activeBtn) {
            btn->setStyleSheet(QString(
                "QPushButton {"
                "  background-color: %1;"
                "  border: 2.5px solid %2;"
                "  border-radius: 9px;"
                "}"
            ).arg(baseHex, selectedRing));
        } else {
            btn->setStyleSheet(QString(
                "QPushButton {"
                "  background-color: %1;"
                "  border: 1px solid %2;"
                "  border-radius: 9px;"
                "}"
                "QPushButton:hover {"
                "  border: 2px solid %3;"
                "}"
            ).arg(baseHex, normalBorder, hoverBorder));
        }
    }

    if (m_customColorBtn) {
        auto* customIconBtn = static_cast<ToolbarIconButton*>(m_customColorBtn);
        const bool isCustomActive = (activeBtn == m_customColorBtn);
        customIconBtn->setDarkMode(isDark);
        customIconBtn->setActive(isCustomActive);
        customIconBtn->setCustomDotColor(isCustomActive ? color : QColor());
    }

    emit colorSelected(m_currentColor);
}

QPushButton* FloatingToolbar::createToolBtn(const QString& iconPath, const QString& tooltip, ToolAction action)
{
    ButtonAccent accent = ButtonAccent::Normal;
    if (action == ToolAction::Cancel) {
        accent = ButtonAccent::Cancel;
    } else if (action == ToolAction::Confirm) {
        accent = ButtonAccent::Confirm;
    }

    auto* btn = new ToolbarIconButton(iconPath, QSize(30, 30), QSize(20, 20), accent, this);
    btn->setToolTip(tooltip);
    btn->setAccessibleName(tooltip);

    connect(btn, &QPushButton::clicked, this, [this, action]() {
        setActiveTool(action);
        emit actionTriggered(action);
    });

    m_actionBtns.insert(action, btn);
    m_toolsLayout->addWidget(btn);
    return btn;
}

void FloatingToolbar::refreshTooltips()
{
    const auto& c = HotkeyConfig::instance().data();
    auto setTip = [this](ToolAction act, const QString& name, const QString& key) {
        if (m_actionBtns.contains(act)) {
            m_actionBtns[act]->setToolTip(key.isEmpty() ? name : QString("%1 (%2)").arg(name, key));
        }
    };

    setTip(ToolAction::Rect, "矩形标注", c.toolRect);
    setTip(ToolAction::Arrow, "箭头标注", c.toolArrow);
    setTip(ToolAction::Pencil, "自由画笔", c.toolPencil);
    setTip(ToolAction::Text, "文字标注", c.toolText);
    setTip(ToolAction::Mosaic, "马赛克遮罩", c.toolMosaic);
    setTip(ToolAction::CharEdit, "单字修改", c.toolCharEdit);
    setTip(ToolAction::Ocr, "提取图中文字", c.snippingOcr);
    setTip(ToolAction::FormulaOcr, "数学公式识别 (LaTeX/Word/Markdown)", QString());
    setTip(ToolAction::ScrollCapture, "长截图 (滚轮辅助滚动)", QString());
    setTip(ToolAction::GifRecord, "GIF 动态录屏 (插件)", QString());
    setTip(ToolAction::Undo, "撤销上一步", c.snippingUndo);
    setTip(ToolAction::Pin, "贴图置顶", c.snippingPin);
    setTip(ToolAction::Save, "保存到文件", c.snippingSave);
    setTip(ToolAction::Cancel, "取消截屏", c.snippingCancel);
    setTip(ToolAction::Confirm, "完成并复制到剪贴板", c.snippingConfirm);
}

void FloatingToolbar::updateThemeStyle()
{
    const bool isDark = ThemeManager::instance().isDarkMode();

    // 统一配置 Miuix 8px 圆角 Tooltip 样式 (按钮本身由 paintEvent 绘制，不挂载 QSS 背景避免冲突)
    if (isDark) {
        setStyleSheet(QStringLiteral(
            "QToolTip {"
            "  background-color: #1C1C1E;"
            "  color: #F2F2F5;"
            "  border: 1px solid #2E2E34;"
            "  padding: 5px 10px;"
            "  border-radius: 8px;"
            "  font-family: \"MiSans\", \"Segoe UI Variable\", \"Segoe UI\", \"Microsoft YaHei UI\", sans-serif;"
            "  font-size: 12px;"
            "}"
        ));
    } else {
        setStyleSheet(QStringLiteral(
            "QToolTip {"
            "  background-color: #FFFFFF;"
            "  color: #1A1A1A;"
            "  border: 1px solid #E5E5EA;"
            "  padding: 5px 10px;"
            "  border-radius: 8px;"
            "  font-family: \"MiSans\", \"Segoe UI Variable\", \"Segoe UI\", \"Microsoft YaHei UI\", sans-serif;"
            "  font-size: 12px;"
            "}"
        ));
    }

    const QString sepStyle = isDark
        ? QStringLiteral("QFrame { background-color: #2C2C30; border: none; margin: 0px 2px; }")
        : QStringLiteral("QFrame { background-color: #EBEBEF; border: none; margin: 0px 2px; }");
    for (auto* sep : m_groupSeparators) {
        if (sep) sep->setStyleSheet(sepStyle);
    }
    if (m_colorSeparator) {
        m_colorSeparator->setStyleSheet(sepStyle);
    }

    // 刷新第二行粗细按钮与色块按钮主题
    for (auto* btn : m_thicknessBtns) {
        auto* iconBtn = static_cast<ToolbarIconButton*>(btn);
        iconBtn->setDarkMode(isDark);
        iconBtn->setActive(btn == m_activeThicknessBtn);
    }
    if (!m_colorBtns.isEmpty()) {
        updateActiveColorButton(m_activeColorBtn ? m_activeColorBtn : m_colorBtns[0], m_currentColor);
    } else if (m_customColorBtn) {
        auto* customIconBtn = static_cast<ToolbarIconButton*>(m_customColorBtn);
        customIconBtn->setDarkMode(isDark);
        customIconBtn->setActive(m_activeColorBtn == m_customColorBtn);
    }

    setActiveTool(m_activeTool);
    update();
}

void FloatingToolbar::setActiveTool(ToolAction action)
{
    m_activeTool = action;
    const bool isDark = ThemeManager::instance().isDarkMode();

    // 当切换到绘图类工具时展开调色板，其它工具收起调色板
    if (action == ToolAction::Rect || action == ToolAction::Arrow ||
        action == ToolAction::Pencil || action == ToolAction::Text) {
        if (m_colorBarWidget && !m_colorBarWidget->isVisible()) {
            m_colorBarWidget->show();
            adjustSize();
        }
    } else {
        if (m_colorBarWidget && m_colorBarWidget->isVisible()) {
            m_colorBarWidget->hide();
            adjustSize();
        }
    }

    // 刷新所有主工具按钮主题与激活态
    for (auto it = m_actionBtns.begin(); it != m_actionBtns.end(); ++it) {
        const ToolAction act = it.key();
        auto* iconBtn = static_cast<ToolbarIconButton*>(it.value());
        const bool isToggleTool = (act == ToolAction::Rect || act == ToolAction::Arrow ||
                                   act == ToolAction::Pencil || act == ToolAction::Text ||
                                   act == ToolAction::Mosaic || act == ToolAction::CharEdit);
        iconBtn->setDarkMode(isDark);
        iconBtn->setActive(isToggleTool && act == action);
    }
}

void FloatingToolbar::updatePosition(const QRect& targetRect, const QRect& screenBoundary)
{
    adjustSize();
    const int panelW = width() - 2 * SHADOW_MARGIN;
    const int panelH = height() - 2 * SHADOW_MARGIN;

    const QRect visibleTarget = targetRect.intersected(screenBoundary);
    const QRect anchor = visibleTarget.isValid() ? visibleTarget : targetRect;

    // 1. 水平对齐：默认靠右对齐选区右边界
    int panelX = anchor.right() - panelW;
    if (panelX < screenBoundary.left() + MARGIN) {
        panelX = screenBoundary.left() + MARGIN;
    }
    if (panelX + panelW > screenBoundary.right() - MARGIN) {
        panelX = screenBoundary.right() - MARGIN - panelW;
    }

    // 2. 垂直自适应翻转算法：下方优先 -> 翻转至上方 -> 内嵌至选区右下角
    int panelY = anchor.bottom() + MARGIN;
    if (panelY + panelH > screenBoundary.bottom() - MARGIN) {
        panelY = anchor.top() - panelH - MARGIN;
        if (panelY < screenBoundary.top() + MARGIN) {
            panelY = anchor.bottom() - panelH - PADDING - 6;
            panelX = anchor.right() - panelW - PADDING - 6;
        }
    }

    // 最终钳制可见面板在屏幕边界内，避免多屏/全屏选区溢出
    if (screenBoundary.width() > panelW + 2 * MARGIN) {
        panelX = std::clamp(panelX, screenBoundary.left() + MARGIN, screenBoundary.right() - MARGIN - panelW);
    } else {
        panelX = screenBoundary.left() + std::max(0, (screenBoundary.width() - panelW) / 2);
    }
    if (screenBoundary.height() > panelH + 2 * MARGIN) {
        panelY = std::clamp(panelY, screenBoundary.top() + MARGIN, screenBoundary.bottom() - MARGIN - panelH);
    } else {
        panelY = screenBoundary.top() + std::max(0, (screenBoundary.height() - panelH) / 2);
    }

    move(panelX - SHADOW_MARGIN, panelY - SHADOW_MARGIN);
}
