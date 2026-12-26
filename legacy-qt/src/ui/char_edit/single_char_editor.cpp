#include "single_char_editor.h"
#include "../common/svg_icon_helper.h"
#include "../../core/theme_manager.h"
#include <QColorDialog>
#include <QKeyEvent>
#include <QListView>
#include <algorithm>

namespace {

void applyCharEditorBarTheme(QWidget* styleBar, QPushButton* colorBtn, qreal dpr)
{
    if (!styleBar) return;
    const bool isDark = ThemeManager::instance().isDarkMode();
    const QString cardBg = isDark ? QStringLiteral("#1C1C1E") : QStringLiteral("#FFFFFF");
    const QString cardBorder = isDark ? QStringLiteral("#2E2E34") : QStringLiteral("#E5E5EA");
    const QString ctrlBg = isDark ? QStringLiteral("#262629") : QStringLiteral("#F0F0F3");
    const QString ctrlHover = isDark ? QStringLiteral("#323236") : QStringLiteral("#E5E5EA");
    const QString text = isDark ? QStringLiteral("#F2F2F5") : QStringLiteral("#1A1A1A");
    const QString primary = isDark ? QStringLiteral("#4C91FF") : QStringLiteral("#3482FF");
    const QString softBg = isDark ? QStringLiteral("#1A2B48") : QStringLiteral("#EBF3FF");
    const QString softText = isDark ? QStringLiteral("#7DB4FF") : QStringLiteral("#1D66DB");
    const QString viewBorder = isDark ? QStringLiteral("#48484E") : QStringLiteral("#D4D4DC");
    const QString dangerBg = isDark ? QStringLiteral("#3A1B1C") : QStringLiteral("#FDECEC");
    const QString danger = isDark ? QStringLiteral("#F25C58") : QStringLiteral("#E53935");

    const QString barBaseCss = QStringLiteral(
        "QWidget#styleBar {"
        "  background-color: %1;"
        "  border: 1px solid %2;"
        "  border-radius: 10px;"
        "}"
        "QPushButton {"
        "  background-color: %3;"
        "  color: %5;"
        "  border: none;"
        "  border-radius: 6px;"
        "  padding: 3px 7px;"
        "  font-family: \"MiSans\", \"Segoe UI Variable\", \"Segoe UI\", \"Microsoft YaHei UI\", sans-serif;"
        "  font-size: 11px;"
        "  font-weight: 600;"
        "}"
        "QPushButton:hover { background-color: %4; }"
        "QPushButton:checked { background-color: %6; color: #FFFFFF; }"
        "QPushButton#eraseBtn { background-color: %7; color: %8; }"
        "QPushButton#eraseBtn:hover { background-color: %8; color: #FFFFFF; }"
    ).arg(cardBg, cardBorder, ctrlBg, ctrlHover, text, primary, dangerBg, danger);

    const QString comboCss = QStringLiteral(
        "QComboBox {"
        "  background-color: %1;"
        "  color: %3;"
        "  border: none;"
        "  border-radius: 6px;"
        "  padding: 2px 6px;"
        "  font-family: \"MiSans\", \"Segoe UI Variable\", \"Segoe UI\", \"Microsoft YaHei UI\", sans-serif;"
        "  font-size: 11px;"
        "  font-weight: 400;"
        "}"
        "QComboBox:hover { background-color: %2; }"
        "QFrame#scrshotComboPopup { background-color: transparent; border: none; }"
        "QComboBox QAbstractItemView {"
        "  background-color: %4;"
        "  color: %3;"
        "  border: 1px solid %5;"
        "  border-radius: 8px;"
        "  padding: 4px;"
        "  selection-background-color: %6;"
        "  selection-color: %7;"
        "  outline: 0;"
        "}"
        "QComboBox QAbstractItemView::item {"
        "  background-color: transparent;"
        "  border-radius: 6px;"
        "  padding: 3px 8px;"
        "}"
    ).arg(ctrlBg, ctrlHover, text, cardBg, viewBorder, softBg, softText);

    styleBar->setStyleSheet(barBaseCss + comboCss);

    if (colorBtn) {
        const QColor iconColor = isDark ? QColor(QStringLiteral("#E4E4EA")) : QColor(QStringLiteral("#333338"));
        colorBtn->setIcon(SvgIconHelper::createIcon(
            QStringLiteral(":/icons/toolbar/tool_palette.svg"),
            QSize(16, 16), iconColor, qMax(qreal(1.0), dpr)));
    }
}

} // namespace

SingleCharEditor::SingleCharEditor(QWidget* parent)
    : QWidget(parent)
{
    setWindowFlags(Qt::SubWindow | Qt::FramelessWindowHint);
    setAttribute(Qt::WA_TranslucentBackground, true);
    setAttribute(Qt::WA_DeleteOnClose, false);

    setupUi();
}

void SingleCharEditor::setupUi()
{
    auto* mainLayout = new QVBoxLayout(this);
    mainLayout->setContentsMargins(0, 0, 0, 0);
    mainLayout->setSpacing(4);

    // 1. 单字原位输入框
    m_lineEdit = new QLineEdit(this);
    m_lineEdit->setAlignment(Qt::AlignCenter);
    m_lineEdit->installEventFilter(this);
    mainLayout->addWidget(m_lineEdit);

    // 2. 悬浮微型 Miuix 微调栏 (无模糊 QGraphicsDropShadowEffect)
    m_styleBar = new QWidget(this);
    m_styleBar->setObjectName(QStringLiteral("styleBar"));

    auto* barLayout = new QHBoxLayout(m_styleBar);
    barLayout->setContentsMargins(6, 4, 6, 4);
    barLayout->setSpacing(4);

    // 字体流派下拉
    m_fontCombo = new QComboBox(m_styleBar);
    m_fontCombo->setView(new QListView(m_fontCombo));
    ThemeManager::polishComboBoxPopup(m_fontCombo);
    m_fontCombo->addItem("黑体", "Microsoft YaHei");
    m_fontCombo->addItem("宋体", "SimSun");
    m_fontCombo->addItem("楷体", "KaiTi");
    m_fontCombo->addItem("等宽", "Consolas");
    connect(m_fontCombo, &QComboBox::currentIndexChanged, this, [this](int index) {
        QString family = m_fontCombo->itemData(index).toString();
        m_font.setFamily(family);
        updateInputStyle();
    });
    barLayout->addWidget(m_fontCombo);

    // 加粗切换
    m_boldBtn = new QPushButton("B", m_styleBar);
    m_boldBtn->setCheckable(true);
    m_boldBtn->setFixedWidth(22);
    m_boldBtn->setToolTip("加粗 (Bold)");
    connect(m_boldBtn, &QPushButton::toggled, this, [this](bool checked) {
        m_isBold = checked;
        m_font.setBold(checked);
        updateInputStyle();
    });
    barLayout->addWidget(m_boldBtn);

    // 字号微调 - / +
    m_sizeMinusBtn = new QPushButton("A-", m_styleBar);
    m_sizeMinusBtn->setToolTip("缩小字号");
    connect(m_sizeMinusBtn, &QPushButton::clicked, this, [this]() {
        if (m_fontSizePt > 6) {
            m_fontSizePt--;
            m_font.setPointSize(m_fontSizePt);
            updateInputStyle();
        }
    });
    barLayout->addWidget(m_sizeMinusBtn);

    m_sizePlusBtn = new QPushButton("A+", m_styleBar);
    m_sizePlusBtn->setToolTip("增大字号");
    connect(m_sizePlusBtn, &QPushButton::clicked, this, [this]() {
        if (m_fontSizePt < 72) {
            m_fontSizePt++;
            m_font.setPointSize(m_fontSizePt);
            updateInputStyle();
        }
    });
    barLayout->addWidget(m_sizePlusBtn);

    // 颜色拾取按钮
    m_colorBtn = new QPushButton(m_styleBar);
    m_colorBtn->setIconSize(QSize(16, 16));
    m_colorBtn->setToolTip("选择文字颜色");
    m_colorBtn->setFixedSize(26, 22);
    connect(m_colorBtn, &QPushButton::clicked, this, [this]() {
        QColor chosen = QColorDialog::getColor(m_textColor, this, "选择文字颜色");
        if (chosen.isValid()) {
            m_textColor = chosen;
            updateInputStyle();
        }
    });
    barLayout->addWidget(m_colorBtn);

    // 一键无痕抹除 (纯背景修补，不保留字)
    m_eraseBtn = new QPushButton(QStringLiteral("无痕抹除"), m_styleBar);
    m_eraseBtn->setObjectName(QStringLiteral("eraseBtn"));
    m_eraseBtn->setToolTip(QStringLiteral("将该字纯背景擦除（清空文字）"));
    connect(m_eraseBtn, &QPushButton::clicked, this, [this]() {
        m_lineEdit->clear();
        commitAndClose();
    });
    barLayout->addWidget(m_eraseBtn);

    mainLayout->addWidget(m_styleBar);

    applyCharEditorBarTheme(m_styleBar, m_colorBtn, devicePixelRatioF());
    connect(&ThemeManager::instance(), &ThemeManager::themeChanged, this, [this]() {
        applyCharEditorBarTheme(m_styleBar, m_colorBtn, devicePixelRatioF());
        updateInputStyle();
    });
}

void SingleCharEditor::updateInputStyle()
{
    m_font.setPointSize(m_fontSizePt);
    m_font.setBold(m_isBold);
    m_lineEdit->setFont(m_font);

    // 计算高对比度 Miuix 蓝色外框与半透明背景
    const bool isDark = ThemeManager::instance().isDarkMode();
    const QString borderHex = isDark ? QStringLiteral("#4C91FF") : QStringLiteral("#3482FF");
    const QString bgStr = QStringLiteral("rgba(%1, %2, %3, 230)")
                              .arg(m_bgColor.red())
                              .arg(m_bgColor.green())
                              .arg(m_bgColor.blue());

    m_lineEdit->setStyleSheet(QStringLiteral(
        "QLineEdit {"
        "  background-color: %1;"
        "  color: %2;"
        "  border: 1.5px dashed %3;"
        "  border-radius: 4px;"
        "  padding: 0px 2px;"
        "}"
    ).arg(bgStr, m_textColor.name(), borderHex));
}

void SingleCharEditor::startEdit(const SingleCharUnit& unit, const QRect& containerBoundary)
{
    m_unit = unit;
    m_textColor = unit.estimatedFgColor;
    m_bgColor = unit.estimatedBgColor;
    m_fontSizePt = unit.estimatedFontSize;
    m_isBold = unit.isBold;

    // 匹配字体流派
    m_font = QFont(unit.estimatedFontFamily, m_fontSizePt, m_isBold ? QFont::Bold : QFont::Normal);
    for (int i = 0; i < m_fontCombo->count(); ++i) {
        if (m_fontCombo->itemData(i).toString() == unit.estimatedFontFamily) {
            m_fontCombo->setCurrentIndex(i);
            break;
        }
    }
    m_boldBtn->setChecked(m_isBold);

    m_lineEdit->setText(unit.character);
    m_lineEdit->selectAll();
    applyCharEditorBarTheme(m_styleBar, m_colorBtn, devicePixelRatioF());
    updateInputStyle();

    // 布局与尺寸计算：输入框精准对齐原字符包围盒
    int editW = (std::max)(32, unit.logicalBox.width() + 6);
    int editH = (std::max)(24, unit.logicalBox.height() + 4);
    m_lineEdit->setFixedSize(editW, editH);

    adjustSize();

    // 确定在全景画布上的放置坐标
    int targetX = unit.logicalBox.center().x() - editW / 2;
    int targetY = unit.logicalBox.top() - 2;

    // 防止微调栏或输入框溢出屏幕容器
    int totalW = (std::max)(editW, m_styleBar->sizeHint().width());
    if (targetX < containerBoundary.left() + 4) targetX = containerBoundary.left() + 4;
    if (targetX + totalW > containerBoundary.right() - 4) targetX = containerBoundary.right() - totalW - 4;

    int totalH = editH + 4 + m_styleBar->sizeHint().height();
    if (targetY + totalH > containerBoundary.bottom() - 4) {
        // 向上翻转
        targetY = unit.logicalBox.top() - totalH - 4;
        if (targetY < containerBoundary.top() + 4) {
            targetY = containerBoundary.top() + 4;
        }
    }

    move(targetX, targetY);
    show();
    raise();
    m_lineEdit->setFocus();
}

QString SingleCharEditor::text() const
{
    return m_lineEdit ? m_lineEdit->text() : QString();
}

void SingleCharEditor::commitAndClose()
{
    QString newText = text();
    hide();
    emit editingCommitted(m_unit, newText, m_textColor, m_font);
}

void SingleCharEditor::cancelAndClose()
{
    hide();
    emit editingCancelled();
}

bool SingleCharEditor::eventFilter(QObject* watched, QEvent* event)
{
    if (watched == m_lineEdit && event->type() == QEvent::KeyPress) {
        auto* keyEvent = static_cast<QKeyEvent*>(event);
        if (keyEvent->key() == Qt::Key_Return || keyEvent->key() == Qt::Key_Enter) {
            commitAndClose();
            return true;
        }
        if (keyEvent->key() == Qt::Key_Tab) {
            QString newText = text();
            int idx = m_unit.charIndexInLine;
            hide();
            emit editingCommitted(m_unit, newText, m_textColor, m_font);
            emit requestNavigateNext(idx);
            return true;
        }
        if (keyEvent->key() == Qt::Key_Backtab) {
            QString newText = text();
            int idx = m_unit.charIndexInLine;
            hide();
            emit editingCommitted(m_unit, newText, m_textColor, m_font);
            emit requestNavigatePrev(idx);
            return true;
        }
        if (keyEvent->key() == Qt::Key_Escape) {
            cancelAndClose();
            return true;
        }
    }

    return QWidget::eventFilter(watched, event);
}
