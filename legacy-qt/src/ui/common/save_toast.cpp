#include "save_toast.h"

#include "../../core/theme_manager.h"

#include <QPainter>
#include <QPainterPath>
#include <QGuiApplication>
#include <QScreen>
#include <QCursor>
#include <QTimer>
#include <QPropertyAnimation>
#include <QEasingCurve>
#include <QFontMetrics>
#include <QDir>

namespace {
constexpr int kMarginBottom = 96;      // 距屏幕底部的留白
constexpr int kShadowMargin = 8;       // 柔和阴影安全留白，防止边缘裁切
constexpr int kPaddingH = 16;
constexpr int kPaddingV = 12;
constexpr int kIconSize = 26;
constexpr int kGap = 12;
constexpr int kMaxPathWidth = 520;     // 路径过长时省略

QFont makeToastFont(qreal pointSize, QFont::Weight weight)
{
    QFont f;
    f.setFamilies({
        QStringLiteral("MiSans"),
        QStringLiteral("Segoe UI Variable"),
        QStringLiteral("Segoe UI"),
        QStringLiteral("Microsoft YaHei UI")
    });
    f.setPointSizeF(pointSize);
    f.setWeight(weight);
    return f;
}
}

SaveToast::SaveToast(QWidget* parent)
    : QWidget(parent)
{
    setWindowFlags(Qt::FramelessWindowHint
                   | Qt::WindowStaysOnTopHint
                   | Qt::Tool
                   | Qt::WindowTransparentForInput);
    setAttribute(Qt::WA_TranslucentBackground, true);
    setAttribute(Qt::WA_ShowWithoutActivating, true);
    setFocusPolicy(Qt::NoFocus);
}

SaveToast::~SaveToast() = default;

void SaveToast::paintEvent(QPaintEvent* event)
{
    Q_UNUSED(event);
    const bool dark = ThemeManager::instance().isDarkMode();

    QPainter painter(this);
    painter.setRenderHint(QPainter::Antialiasing, true);
    painter.setRenderHint(QPainter::TextAntialiasing, true);

    const QRectF panelRect = QRectF(rect()).adjusted(
        kShadowMargin, kShadowMargin, -kShadowMargin, -kShadowMargin);
    if (panelRect.isEmpty()) return;
    const qreal radius = qMin(qreal(18.0), panelRect.height() / 2.0);

    // ---- Miuix 柔和阴影 ----
    const double baseAlpha = dark ? 28.0 : 16.0;
    for (int r = kShadowMargin; r >= 1; --r) {
        const double ratio = 1.0 - (static_cast<double>(r) / kShadowMargin);
        const int alpha = static_cast<int>(baseAlpha * ratio * ratio);
        if (alpha > 0) {
            const QRectF shadowRect = panelRect.adjusted(-r, -r + 1.5, r, r + 1.5);
            painter.setPen(Qt::NoPen);
            painter.setBrush(QColor(0, 0, 0, alpha));
            painter.drawRoundedRect(shadowRect, radius + r * 0.4, radius + r * 0.4);
        }
    }

    // ---- Miuix 18px 胶囊底板 ----
    const QColor bg = dark ? QColor(QStringLiteral("#1C1C1E")) : QColor(QStringLiteral("#FFFFFF"));
    const QColor border = dark ? QColor(QStringLiteral("#2E2E34")) : QColor(QStringLiteral("#E5E5EA"));
    painter.setPen(QPen(border, 1.0));
    painter.setBrush(bg);
    painter.drawRoundedRect(panelRect.adjusted(0.5, 0.5, -0.5, -0.5), radius, radius);

    // ---- 成功徽标 (Miuix Emerald 圆形对勾) ----
    const qreal cy = panelRect.center().y();
    const QRectF iconRect(panelRect.left() + kPaddingH, cy - kIconSize / 2.0, kIconSize, kIconSize);
    painter.setPen(Qt::NoPen);
    painter.setBrush(dark ? QColor(QStringLiteral("#34C782")) : QColor(QStringLiteral("#1AAD6E")));
    painter.drawEllipse(iconRect);

    QPen checkPen(Qt::white, 2.2);
    checkPen.setCapStyle(Qt::RoundCap);
    checkPen.setJoinStyle(Qt::RoundJoin);
    painter.setPen(checkPen);
    painter.drawPolyline(QPolygonF({
        QPointF(iconRect.left() + iconRect.width() * 0.28, iconRect.top() + iconRect.height() * 0.52),
        QPointF(iconRect.left() + iconRect.width() * 0.44, iconRect.top() + iconRect.height() * 0.68),
        QPointF(iconRect.left() + iconRect.width() * 0.73, iconRect.top() + iconRect.height() * 0.34)
    }));

    // ---- 文本 ----
    const int textLeft = qRound(panelRect.left()) + kPaddingH + kIconSize + kGap;
    const int textWidth = qMax(0, qRound(panelRect.right()) - textLeft - kPaddingH);

    const QFont titleFont = makeToastFont(9.5, QFont::DemiBold);
    const QFontMetrics titleFm(titleFont);

    const QFont subFont = makeToastFont(8.5, QFont::Normal);
    const QFontMetrics subFm(subFont);

    const QColor titleColor = dark ? QColor(QStringLiteral("#F2F2F5")) : QColor(QStringLiteral("#1A1A1A"));
    const QColor subColor = dark ? QColor(QStringLiteral("#A0A0A8")) : QColor(QStringLiteral("#666666"));

    if (m_subtitle.isEmpty()) {
        painter.setPen(titleColor);
        painter.setFont(titleFont);
        painter.drawText(QRect(textLeft, qRound(panelRect.top()), textWidth, qRound(panelRect.height())),
                         Qt::AlignLeft | Qt::AlignVCenter,
                         titleFm.elidedText(m_title, Qt::ElideRight, textWidth));
        return;
    }

    const int titleH = titleFm.height();
    const int subH = subFm.height();
    const int totalH = titleH + subH + 2;
    const int top = qRound(panelRect.top()) + (qRound(panelRect.height()) - totalH) / 2;

    painter.setFont(titleFont);
    painter.setPen(titleColor);
    painter.drawText(QRect(textLeft, top, textWidth, titleH),
                     Qt::AlignLeft | Qt::AlignVCenter,
                     titleFm.elidedText(m_title, Qt::ElideRight, textWidth));

    painter.setFont(subFont);
    painter.setPen(subColor);
    painter.drawText(QRect(textLeft, top + titleH + 2, textWidth, subH),
                     Qt::AlignLeft | Qt::AlignVCenter,
                     subFm.elidedText(m_subtitle, Qt::ElideMiddle, textWidth));
}

void SaveToast::showToast(const QString& title, const QString& subtitle)
{
    auto* toast = new SaveToast();
    toast->m_title = title;
    toast->m_subtitle = subtitle;

    const QFont titleFont = makeToastFont(9.5, QFont::DemiBold);
    const QFontMetrics titleFm(titleFont);

    const QFont subFont = makeToastFont(8.5, QFont::Normal);
    const QFontMetrics subFm(subFont);

    int textWidth = titleFm.horizontalAdvance(title);
    if (!subtitle.isEmpty()) {
        textWidth = qMax(textWidth, qMin(kMaxPathWidth, subFm.horizontalAdvance(subtitle)));
    }

    const int textHeight = subtitle.isEmpty()
        ? titleFm.height()
        : titleFm.height() + subFm.height() + 2;

    // 文本可用宽度 = 面板宽度 - 左侧图标区 - 右侧留白
    const int panelW = kPaddingH + kIconSize + kGap + textWidth + kPaddingH;
    const int panelH = qMax(kPaddingV * 2 + kIconSize, kPaddingV * 2 + textHeight);
    toast->setFixedSize(panelW + 2 * kShadowMargin, panelH + 2 * kShadowMargin);

    // 优先显示在鼠标所在屏幕，其次主屏
    QScreen* screen = QGuiApplication::screenAt(QCursor::pos());
    if (!screen) screen = QGuiApplication::primaryScreen();
    const QRect avail = screen->availableGeometry();
    toast->move(avail.center().x() - toast->width() / 2,
                avail.bottom() - toast->height() - kMarginBottom);

    toast->setWindowOpacity(0.0);
    toast->show();

    QPropertyAnimation* fade = new QPropertyAnimation(toast, "windowOpacity", toast);
    fade->setDuration(160);
    fade->setStartValue(0.0);
    fade->setEndValue(1.0);
    fade->setEasingCurve(QEasingCurve::OutCubic);
    fade->start(QAbstractAnimation::DeleteWhenStopped);

    // 2.6 秒后淡出并销毁
    QTimer::singleShot(2600, toast, [toast]() {
        QPropertyAnimation* out = new QPropertyAnimation(toast, "windowOpacity", toast);
        out->setDuration(320);
        out->setStartValue(toast->windowOpacity());
        out->setEndValue(0.0);
        out->setEasingCurve(QEasingCurve::InCubic);
        out->start(QAbstractAnimation::DeleteWhenStopped);
        QObject::connect(out, &QPropertyAnimation::finished, toast, &QObject::deleteLater);
    });
}
