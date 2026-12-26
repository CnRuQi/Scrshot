#include "pin_window.h"
#include "../../core/hotkey_config.h"
#include "../../core/theme_manager.h"
#include "../../core/ocr/ocr_manager.h"
#include "../../core/export/image_exporter.h"
#include "../common/save_helper.h"
#include "../common/svg_icon_helper.h"
#include <QDateTime>
#include <QPointer>
#include <QScreen>
#include <QCursor>
#include "../ocr/ocr_result_dialog.h"
#include <QPainter>
#include <QPainterPath>
#include <QMouseEvent>
#include <QWheelEvent>
#include <QContextMenuEvent>
#include <QMenu>
#include <QApplication>
#include <QClipboard>
#include <algorithm>

PinWindow::PinWindow(const QPixmap& pixmap, const QRect& initialGeometry, QWidget* parent)
    : QWidget(parent), m_originalPixmap(pixmap)
{
    // 设置无边框、透明底色、置顶、独立工具窗口属性
    setWindowFlags(Qt::FramelessWindowHint | Qt::WindowStaysOnTopHint | Qt::Tool);
    setAttribute(Qt::WA_TranslucentBackground, true);
    setAttribute(Qt::WA_DeleteOnClose, true);
    setCursor(Qt::SizeAllCursor);

    // 将窗口大小向外扩展 SHADOW_MARGIN，使得内容依然精准停留在截图原位，但四周呈现立体悬浮阴影
    QRect winGeom = initialGeometry.adjusted(-SHADOW_MARGIN, -SHADOW_MARGIN, SHADOW_MARGIN, SHADOW_MARGIN);
    setGeometry(winGeom);

    connect(&ThemeManager::instance(), &ThemeManager::themeChanged, this, [this]() {
        update();
    });

    show();
    activateWindow();
    raise();
}

QRect PinWindow::contentRect() const
{
    return rect().adjusted(SHADOW_MARGIN, SHADOW_MARGIN, -SHADOW_MARGIN, -SHADOW_MARGIN);
}

void PinWindow::paintEvent(QPaintEvent* /*event*/)
{
    if (m_originalPixmap.isNull()) return;

    QPainter painter(this);
    painter.setRenderHint(QPainter::Antialiasing, true);
    painter.setRenderHint(QPainter::SmoothPixmapTransform, true);

    QRect cRect = contentRect();
    if (cRect.isEmpty()) return;

    const bool isDark = ThemeManager::instance().isDarkMode();
    const qreal cornerRadius = (std::min)(qreal(8.0), (std::min)(cRect.width(), cRect.height()) * 0.25);

    // 1. 绘制多层高柔和度 Miuix 悬浮阴影
    const double baseAlpha = isDark ? 36.0 : 22.0;
    for (int r = SHADOW_MARGIN; r >= 1; --r) {
        const QRectF shadowRect = QRectF(cRect).adjusted(-r, -r + 2.0, r, r + 2.0);
        const double ratio = 1.0 - (static_cast<double>(r) / SHADOW_MARGIN);
        const int alpha = static_cast<int>(baseAlpha * ratio * ratio);
        if (alpha > 0) {
            painter.setPen(Qt::NoPen);
            painter.setBrush(QColor(0, 0, 0, alpha));
            painter.drawRoundedRect(shadowRect, cornerRadius + r * 0.4, cornerRadius + r * 0.4);
        }
    }

    // 2. 按 8px 圆角裁切并绘制贴图实体画面
    painter.save();
    QPainterPath clipPath;
    clipPath.addRoundedRect(QRectF(cRect), cornerRadius, cornerRadius);
    painter.setClipPath(clipPath);
    painter.setOpacity(m_opacity);
    painter.drawPixmap(cRect, m_originalPixmap);
    painter.restore();

    // 3. 绘制 Miuix 蓝色悬浮描边 (悬停时高亮，常态保持清晰柔和边界)
    QColor primaryBlue = isDark ? QColor(QStringLiteral("#4C91FF")) : QColor(QStringLiteral("#3482FF"));
    primaryBlue.setAlpha(m_isHovered ? 240 : 165);
    painter.setPen(QPen(primaryBlue, m_isHovered ? 1.8 : 1.2));
    painter.setBrush(Qt::NoBrush);
    painter.drawRoundedRect(QRectF(cRect).adjusted(0.5, 0.5, -0.5, -0.5), cornerRadius, cornerRadius);

    // 4. 绘制 1px 细腻内高光描边
    painter.setPen(QPen(QColor(255, 255, 255, isDark ? 36 : 95), 1.0));
    painter.drawRoundedRect(QRectF(cRect).adjusted(1.5, 1.5, -1.5, -1.5),
                            (std::max)(qreal(0.0), cornerRadius - 1.0),
                            (std::max)(qreal(0.0), cornerRadius - 1.0));
}

void PinWindow::enterEvent(QEnterEvent* /*event*/)
{
    m_isHovered = true;
    update();
}

void PinWindow::leaveEvent(QEvent* /*event*/)
{
    m_isHovered = false;
    update();
}

void PinWindow::mousePressEvent(QMouseEvent* event)
{
    if (event->button() == Qt::LeftButton) {
        m_isDragging = true;
        m_dragStartPos = event->globalPosition().toPoint() - frameGeometry().topLeft();
        event->accept();
    }
}

void PinWindow::mouseMoveEvent(QMouseEvent* event)
{
    if (m_isDragging && (event->buttons() & Qt::LeftButton)) {
        move(event->globalPosition().toPoint() - m_dragStartPos);
        event->accept();
    }
}

void PinWindow::mouseReleaseEvent(QMouseEvent* event)
{
    if (event->button() == Qt::LeftButton) {
        m_isDragging = false;
        event->accept();
    }
}

void PinWindow::wheelEvent(QWheelEvent* event)
{
    int numDegrees = event->angleDelta().y() / 8;
    int numSteps = numDegrees / 15;
    if (numSteps == 0) {
        event->accept();
        return;
    }

    if (event->modifiers() & Qt::ControlModifier) {
        // Ctrl + 滚轮：动态调节透明度 (10% ~ 100%)
        m_opacity += (numSteps * 0.05);
        m_opacity = std::clamp(m_opacity, 0.10, 1.0);
        update();
    } else {
        // 普通滚轮：以鼠标当前位置为锚点进行等比缩放
        double factor = (numSteps > 0) ? 1.10 : 0.90;
        double newScale = m_scaleFactor * factor;

        // 限制缩放范围在 20% ~ 500%
        if (newScale >= 0.20 && newScale <= 5.0) {
            m_scaleFactor = newScale;

            QPoint mousePos = event->position().toPoint();
            const qreal pixDpr = m_originalPixmap.devicePixelRatio() > 0.0 ? m_originalPixmap.devicePixelRatio() : 1.0;
            int newW = static_cast<int>(m_originalPixmap.width() / pixDpr * m_scaleFactor) + 2 * SHADOW_MARGIN;
            int newH = static_cast<int>(m_originalPixmap.height() / pixDpr * m_scaleFactor) + 2 * SHADOW_MARGIN;

            // 保持鼠标下的相对像素点稳定
            double rx = static_cast<double>(mousePos.x()) / width();
            double ry = static_cast<double>(mousePos.y()) / height();

            QPoint globalMouse = event->globalPosition().toPoint();
            int targetX = globalMouse.x() - static_cast<int>(newW * rx);
            int targetY = globalMouse.y() - static_cast<int>(newH * ry);

            setGeometry(targetX, targetY, newW, newH);
            update();
        }
    }
    event->accept();
}

void PinWindow::triggerOcr()
{
    auto* dialog = new OcrResultDialog();
    dialog->setAttribute(Qt::WA_DeleteOnClose);
    dialog->setImage(m_originalPixmap);
    dialog->show();
    dialog->raise();
    dialog->activateWindow();

    // 使用 QPointer 守卫，避免用户在识别完成前关闭弹窗导致野指针崩溃
    QPointer<OcrResultDialog> guard(dialog);
    OcrManager::instance().recognizeAsync(m_originalPixmap.toImage(), m_originalPixmap.devicePixelRatio(), [guard](const OcrResult& res, const QString& engineName) {
        if (!guard) return;
        guard->setResult(res, engineName);
    });
}

void PinWindow::contextMenuEvent(QContextMenuEvent* event)
{
    const auto& c = HotkeyConfig::instance().data();
    QMenu menu(this);
    ThemeManager::polishRoundedPopup(&menu);

    auto* ocrAct = menu.addAction(QStringLiteral("识别图中文字 (%1)").arg(c.pinOcr.isEmpty() ? QStringLiteral("Ctrl+O") : c.pinOcr));
    menu.addSeparator();
    auto* copyAct = menu.addAction(QStringLiteral("复制图片 (%1)").arg(c.pinCopy.isEmpty() ? QStringLiteral("Ctrl+C") : c.pinCopy));
    auto* saveAct = menu.addAction(QStringLiteral("保存图片为... (%1)").arg(c.pinSave.isEmpty() ? QStringLiteral("Ctrl+S") : c.pinSave));
    menu.addSeparator();
    auto* closeAct = menu.addAction(QStringLiteral("关闭贴图 (%1 / 双击)").arg(c.pinClose.isEmpty() ? QStringLiteral("Esc") : c.pinClose));

    QAction* actions[] = { ocrAct, copyAct, saveAct, closeAct };
    for (QAction* act : actions) {
        act->setIconVisibleInMenu(true);
    }

    auto refreshMenuTheme = [this, &menu, ocrAct, copyAct, saveAct, closeAct]() {
        const bool isDark = ThemeManager::instance().isDarkMode();
        menu.setStyleSheet(ThemeManager::instance().getPinMenuStyle());

        QScreen* sc = screen();
        const qreal dpr = sc ? qMax(qreal(1.0), sc->devicePixelRatio()) : qMax(qreal(1.0), devicePixelRatioF());
        const QSize iconSize(16, 16);
        const QColor normalColor = isDark ? QColor(QStringLiteral("#E4E4EA")) : QColor(QStringLiteral("#333338"));
        const QColor activeColor = isDark ? QColor(QStringLiteral("#7DB4FF")) : QColor(QStringLiteral("#1D66DB"));
        const QColor dangerColor = isDark ? QColor(QStringLiteral("#F25C58")) : QColor(QStringLiteral("#E53935"));

        ocrAct->setIcon(SvgIconHelper::createMenuIcon(QStringLiteral(":/icons/toolbar/tool_ocr.svg"), iconSize, normalColor, activeColor, dpr));
        copyAct->setIcon(SvgIconHelper::createMenuIcon(QStringLiteral(":/icons/ui/ui_copy.svg"), iconSize, normalColor, activeColor, dpr));
        saveAct->setIcon(SvgIconHelper::createMenuIcon(QStringLiteral(":/icons/toolbar/tool_save.svg"), iconSize, normalColor, activeColor, dpr));
        closeAct->setIcon(SvgIconHelper::createMenuIcon(QStringLiteral(":/icons/toolbar/tool_cancel.svg"), iconSize, normalColor, dangerColor, dpr));
    };
    refreshMenuTheme();
    connect(&ThemeManager::instance(), &ThemeManager::themeChanged, &menu, refreshMenuTheme);

    QAction* selected = menu.exec(event->globalPos());
    if (selected == ocrAct) {
        triggerOcr();
    } else if (selected == copyAct) {
        QApplication::clipboard()->setPixmap(m_originalPixmap);
    } else if (selected == saveAct) {
        saveToConfiguredPath();
    } else if (selected == closeAct) {
        close();
    }
}

void PinWindow::mouseDoubleClickEvent(QMouseEvent* event)
{
    if (event->button() == Qt::LeftButton) {
        close();
    }
}

void PinWindow::keyPressEvent(QKeyEvent* event)
{
    const auto& c = HotkeyConfig::instance().data();
    if (HotkeyConfig::matches(event, c.pinClose) || event->key() == Qt::Key_Escape) {
        close();
        return;
    }
    if (HotkeyConfig::matches(event, c.pinOcr) ||
        ((event->modifiers() & Qt::ControlModifier) && event->key() == Qt::Key_O) ||
        (event->modifiers() == Qt::NoModifier && event->key() == Qt::Key_O)) {
        triggerOcr();
        return;
    }
    if (HotkeyConfig::matches(event, c.pinCopy) ||
        ((event->modifiers() & Qt::ControlModifier) && event->key() == Qt::Key_C)) {
        QApplication::clipboard()->setPixmap(m_originalPixmap);
        return;
    }
    if (HotkeyConfig::matches(event, c.pinSave) ||
        ((event->modifiers() & Qt::ControlModifier) && event->key() == Qt::Key_S)) {
        saveToConfiguredPath();
        return;
    }
    QWidget::keyPressEvent(event);
}

void PinWindow::saveToConfiguredPath()
{
    const QString defaultName = QString("Scrshot_Pin_%1.png").arg(QDateTime::currentDateTime().toString("yyyyMMdd_hhmmss"));
    // 统一保存策略：已配置自定义目录则直接落盘, 否则弹窗并记忆上次位置
    SaveHelper::save(this, defaultName, QStringLiteral("保存贴图"),
                     ImageExporter::getSaveFileFilter(),
                     [this](const QString& filePath) {
                         return ImageExporter::saveImage(m_originalPixmap.toImage(), filePath);
                     });
}
