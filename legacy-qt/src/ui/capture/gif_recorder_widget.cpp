#include "gif_recorder_widget.h"
#include "../common/save_helper.h"
#include "../common/svg_icon_helper.h"
#include "../../core/screen_capturer.h"
#include "../../core/theme_manager.h"
#include <QPainter>
#include <QPainterPath>
#include <QMessageBox>
#include <QDateTime>
#include <QFile>
#include <QScreen>
#include <QGuiApplication>
#include <QPaintEvent>
#include <QDebug>
#include <cmath>

#ifdef Q_OS_WIN
#include <windows.h>
#ifndef WDA_EXCLUDEFROMCAPTURE
#define WDA_EXCLUDEFROMCAPTURE 0x00000011
#endif
#endif

namespace {

constexpr int kGifCapsuleShadowMargin = 8;

class MiuixGifCapsule : public QWidget
{
public:
    explicit MiuixGifCapsule(QWidget* parent = nullptr)
        : QWidget(parent, Qt::FramelessWindowHint | Qt::WindowStaysOnTopHint | Qt::Tool)
    {
        setAttribute(Qt::WA_TranslucentBackground, true);
    }

protected:
    void paintEvent(QPaintEvent* /*event*/) override
    {
        QPainter painter(this);
        painter.setRenderHint(QPainter::Antialiasing, true);

        const QRectF panelRect = QRectF(rect()).adjusted(
            kGifCapsuleShadowMargin, kGifCapsuleShadowMargin,
            -kGifCapsuleShadowMargin, -kGifCapsuleShadowMargin);
        if (panelRect.isEmpty()) return;

        const bool isDark = ThemeManager::instance().isDarkMode();
        const qreal radius = qMin(qreal(18.0), panelRect.height() / 2.0);

        const double baseAlpha = isDark ? 28.0 : 16.0;
        for (int r = kGifCapsuleShadowMargin; r >= 1; --r) {
            const double ratio = 1.0 - (static_cast<double>(r) / kGifCapsuleShadowMargin);
            const int alpha = static_cast<int>(baseAlpha * ratio * ratio);
            if (alpha > 0) {
                const QRectF shadowRect = panelRect.adjusted(-r, -r + 1.5, r, r + 1.5);
                painter.setPen(Qt::NoPen);
                painter.setBrush(QColor(0, 0, 0, alpha));
                painter.drawRoundedRect(shadowRect, radius + r * 0.4, radius + r * 0.4);
            }
        }

        const QColor bg = isDark ? QColor(QStringLiteral("#1C1C1E")) : QColor(QStringLiteral("#FFFFFF"));
        const QColor border = isDark ? QColor(QStringLiteral("#2E2E34")) : QColor(QStringLiteral("#E5E5EA"));
        painter.setPen(QPen(border, 1.0));
        painter.setBrush(bg);
        painter.drawRoundedRect(panelRect.adjusted(0.5, 0.5, -0.5, -0.5), radius, radius);
    }
};

class StatusDotWidget : public QWidget
{
public:
    explicit StatusDotWidget(QWidget* parent = nullptr)
        : QWidget(parent)
    {
        setFixedSize(10, 10);
        setAttribute(Qt::WA_TranslucentBackground, true);
    }

    void setRecording(bool recording)
    {
        if (m_recording != recording) {
            m_recording = recording;
            update();
        }
    }

protected:
    void paintEvent(QPaintEvent* /*event*/) override
    {
        QPainter painter(this);
        painter.setRenderHint(QPainter::Antialiasing, true);
        const bool isDark = ThemeManager::instance().isDarkMode();
        const QColor dotColor = m_recording
            ? (isDark ? QColor(QStringLiteral("#F25C58")) : QColor(QStringLiteral("#E53935")))
            : (isDark ? QColor(QStringLiteral("#F5A623")) : QColor(QStringLiteral("#E88B00")));
        painter.setPen(Qt::NoPen);
        painter.setBrush(dotColor);
        painter.drawEllipse(QRectF(1.0, 1.0, 8.0, 8.0));
    }

private:
    bool m_recording = false;
};

QIcon makeRecordDotIcon(const QColor& color, qreal dpr)
{
    const qreal safeDpr = qMax(qreal(1.0), dpr);
    auto render = [&color](qreal scale) {
        const int px = qMax(1, qRound(14.0 * scale));
        QPixmap pix(px, px);
        pix.fill(Qt::transparent);
        pix.setDevicePixelRatio(scale);
        QPainter p(&pix);
        p.setRenderHint(QPainter::Antialiasing, true);
        p.setPen(Qt::NoPen);
        p.setBrush(color);
        p.drawEllipse(QRectF(2.5, 2.5, 9.0, 9.0));
        return pix;
    };
    QIcon icon;
    icon.addPixmap(render(1.0));
    icon.addPixmap(render(2.0));
    if (std::abs(safeDpr - 1.0) > 0.01 && std::abs(safeDpr - 2.0) > 0.01) {
        icon.addPixmap(render(safeDpr));
    }
    return icon;
}

} // namespace

// -------------------------------------------------------------
// GifOutlineFrame: 红色虚线录制框 (鼠标完全穿透至底层)
// -------------------------------------------------------------
GifOutlineFrame::GifOutlineFrame(QWidget* parent)
    : QWidget(parent)
{
    setWindowFlags(Qt::FramelessWindowHint | Qt::WindowStaysOnTopHint | Qt::Tool);
    setAttribute(Qt::WA_TranslucentBackground, true);
    setAttribute(Qt::WA_TransparentForMouseEvents, true);
    setAttribute(Qt::WA_DeleteOnClose, false);

#ifdef Q_OS_WIN
    SetWindowDisplayAffinity(reinterpret_cast<HWND>(winId()), WDA_EXCLUDEFROMCAPTURE);
#endif
    connect(&ThemeManager::instance(), &ThemeManager::themeChanged, this, [this]() {
        update();
    });
}

void GifOutlineFrame::setOutlineRect(const QRect& rect)
{
    setGeometry(rect.adjusted(-4, -4, 4, 4));
    update();
}

void GifOutlineFrame::setRecordingState(bool isRecording)
{
    m_isRecording = isRecording;
    update();
}

void GifOutlineFrame::paintEvent(QPaintEvent* /*event*/)
{
    QPainter painter(this);
    painter.setRenderHint(QPainter::Antialiasing, true);

    const bool isDark = ThemeManager::instance().isDarkMode();
    QColor penColor = m_isRecording
        ? (isDark ? QColor(QStringLiteral("#F25C58")) : QColor(QStringLiteral("#E53935")))
        : (isDark ? QColor(QStringLiteral("#F5A623")) : QColor(QStringLiteral("#E88B00")));
    penColor.setAlpha(235);
    QPen pen(penColor, 2.0, Qt::DashLine);
    painter.setPen(pen);
    painter.setBrush(Qt::NoBrush);
    painter.drawRect(rect().adjusted(1, 1, -1, -1));
}

// -------------------------------------------------------------
// 多帧动图 GIF89a 独立编码器
// -------------------------------------------------------------
static bool encodeMultiFrameGif(const QString& filePath, const std::vector<QImage>& frames, int delayCentiseconds = 10)
{
    if (frames.empty()) return false;

    QFile file(filePath);
    if (!file.open(QIODevice::WriteOnly)) return false;

    int width = frames[0].width();
    int height = frames[0].height();

    // 1. GIF89a Header
    file.write("GIF89a", 6);

    // 2. Logical Screen Descriptor
    QImage firstIndexed = frames[0].convertToFormat(QImage::Format_Indexed8);
    const auto firstColors = firstIndexed.colorTable();
    int colorCount = qMin(256, (int)firstColors.size());

    char lsd[7];
    lsd[0] = (char)(width & 0xFF);
    lsd[1] = (char)((width >> 8) & 0xFF);
    lsd[2] = (char)(height & 0xFF);
    lsd[3] = (char)((height >> 8) & 0xFF);
    lsd[4] = '\xF7'; // Global Color Table Flag, 256 colors
    lsd[5] = 0;
    lsd[6] = 0;
    file.write(lsd, 7);

    // 3. Global Color Table (768 字节)
    for (int i = 0; i < 256; ++i) {
        if (i < colorCount) {
            QRgb rgb = firstColors[i];
            char rgbBuf[3] = {(char)qRed(rgb), (char)qGreen(rgb), (char)qBlue(rgb)};
            file.write(rgbBuf, 3);
        } else {
            file.write("\x00\x00\x00", 3);
        }
    }

    // 4. Netscape 2.0 Loop Extension (循环播放动画)
    char netscape[19] = {
        '\x21', '\xFF', '\x0B',
        'N', 'E', 'T', 'S', 'C', 'A', 'P', 'E', '2', '.', '0',
        '\x03', '\x01', '\x00', '\x00', '\x00'
    };
    file.write(netscape, 19);

    // 5. 逐帧写入图像
    for (const auto& rawFrame : frames) {
        QImage indexed = rawFrame.convertToFormat(QImage::Format_Indexed8);
        const auto colorTable = indexed.colorTable();
        int localColorCount = qMin(256, (int)colorTable.size());

        // Graphic Control Extension (单帧延迟时间)
        char gce[8] = {
            '\x21', '\xF9', '\x04',
            '\x00',
            (char)(delayCentiseconds & 0xFF),
            (char)((delayCentiseconds >> 8) & 0xFF),
            '\x00', '\x00'
        };
        file.write(gce, 8);

        // Image Descriptor
        char id[10] = {
            '\x2C',
            '\x00', '\x00', '\x00', '\x00',
            (char)(width & 0xFF), (char)((width >> 8) & 0xFF),
            (char)(height & 0xFF), (char)((height >> 8) & 0xFF),
            '\x87' // 存在局部颜色表, 256 色
        };
        file.write(id, 10);

        // Local Color Table
        for (int i = 0; i < 256; ++i) {
            if (i < localColorCount) {
                QRgb rgb = colorTable[i];
                char rgbBuf[3] = {(char)qRed(rgb), (char)qGreen(rgb), (char)qBlue(rgb)};
                file.write(rgbBuf, 3);
            } else {
                file.write("\x00\x00\x00", 3);
            }
        }

        // 栅格像素数据 LZW 压缩流
        const int initCodeSize = 8;
        file.putChar((char)initCodeSize);
        const int clearCode = 1 << initCodeSize; // 256
        const int endCode = clearCode + 1;       // 257

        std::vector<int> prefix(5003, -1);
        std::vector<int> suffix(5003, -1);
        std::vector<int> code(5003, -1);

        auto clearTable = [&]() {
            std::fill(prefix.begin(), prefix.end(), -1);
            std::fill(suffix.begin(), suffix.end(), -1);
            std::fill(code.begin(), code.end(), -1);
        };
        clearTable();

        int n_bits = initCodeSize + 1;
        int maxcode = (1 << n_bits);
        int free_ent = clearCode + 2;

        unsigned int cur_accum = 0;
        int cur_bits = 0;
        std::vector<char> packet;

        auto flushPacket = [&]() {
            if (!packet.empty()) {
                file.putChar((char)packet.size());
                file.write(packet.data(), (qint64)packet.size());
                packet.clear();
            }
        };

        auto writeBits = [&](int c) {
            cur_accum |= (unsigned int)(c << cur_bits);
            cur_bits += n_bits;
            while (cur_bits >= 8) {
                packet.push_back((char)(cur_accum & 0xFF));
                if (packet.size() == 254) flushPacket();
                cur_accum >>= 8;
                cur_bits -= 8;
            }
        };

        writeBits(clearCode);

        int ent = -1;
        for (int y = 0; y < height; ++y) {
            const uchar* scanline = indexed.constScanLine(y);
            for (int x = 0; x < width; ++x) {
                int c = scanline[x];
                if (ent == -1) { ent = c; continue; }

                int disp = ((c << 4) ^ ent);
                int h = (ent << 8) | c;
                int i = h % 5003;
                if (disp == 0) disp = 1;

                bool found = false;
                while (code[i] != -1) {
                    if (prefix[i] == ent && suffix[i] == c) {
                        ent = code[i];
                        found = true;
                        break;
                    }
                    i = (i + disp) % 5003;
                }

                if (!found) {
                    writeBits(ent);
                    if (free_ent < 4096) {
                        prefix[i] = ent;
                        suffix[i] = c;
                        code[i] = free_ent++;
                        if (free_ent > maxcode && n_bits < 12) {
                            n_bits++;
                            maxcode = (1 << n_bits);
                        }
                    } else {
                        writeBits(clearCode);
                        clearTable();
                        n_bits = initCodeSize + 1;
                        maxcode = (1 << n_bits);
                        free_ent = clearCode + 2;
                    }
                    ent = c;
                }
            }
        }
        if (ent != -1) writeBits(ent);
        writeBits(endCode);

        if (cur_bits > 0) packet.push_back((char)(cur_accum & 0xFF));
        flushPacket();
        file.putChar('\x00');
    }

    // 6. Trailer 0x3B
    file.putChar('\x3B');
    file.close();
    return true;
}

// -------------------------------------------------------------
// GifRecordSession: 动态录屏控制器
// -------------------------------------------------------------
GifRecordSession::GifRecordSession(QObject* parent)
    : QObject(parent)
{
    m_outlineFrame = new GifOutlineFrame(nullptr);

    m_barWidget = new MiuixGifCapsule(nullptr);
#ifdef Q_OS_WIN
    SetWindowDisplayAffinity(reinterpret_cast<HWND>(m_barWidget->winId()), WDA_EXCLUDEFROMCAPTURE);
#endif

    auto* container = new QWidget(m_barWidget);
    container->setObjectName(QStringLiteral("barContainer"));
    container->setAttribute(Qt::WA_TranslucentBackground, true);

    auto* layout = new QHBoxLayout(container);
    layout->setContentsMargins(14, 6, 8, 6);
    layout->setSpacing(10);

    auto* statusDot = new StatusDotWidget(container);
    statusDot->setObjectName(QStringLiteral("statusDot"));
    layout->addWidget(statusDot);

    m_statusLabel = new QLabel(QStringLiteral("录制准备就绪"), container);
    m_statusLabel->setObjectName(QStringLiteral("statusLabel"));
    layout->addWidget(m_statusLabel);

    m_recordBtn = new QPushButton(QStringLiteral("开始录制"), container);
    m_recordBtn->setObjectName(QStringLiteral("recBtn"));
    m_recordBtn->setIconSize(QSize(14, 14));
    m_recordBtn->setCursor(Qt::PointingHandCursor);
    m_recordBtn->setFocusPolicy(Qt::NoFocus);
    connect(m_recordBtn, &QPushButton::clicked, this, &GifRecordSession::startRecording);
    layout->addWidget(m_recordBtn);

    m_stopBtn = new QPushButton(QStringLiteral("停止并保存"), container);
    m_stopBtn->setObjectName(QStringLiteral("stopBtn"));
    m_stopBtn->setIconSize(QSize(14, 14));
    m_stopBtn->setCursor(Qt::PointingHandCursor);
    m_stopBtn->setFocusPolicy(Qt::NoFocus);
    m_stopBtn->hide();
    connect(m_stopBtn, &QPushButton::clicked, this, &GifRecordSession::stopAndSave);
    layout->addWidget(m_stopBtn);

    m_cancelBtn = new QPushButton(QStringLiteral("取消"), container);
    m_cancelBtn->setObjectName(QStringLiteral("cancelBtn"));
    m_cancelBtn->setIconSize(QSize(14, 14));
    m_cancelBtn->setCursor(Qt::PointingHandCursor);
    m_cancelBtn->setFocusPolicy(Qt::NoFocus);
    connect(m_cancelBtn, &QPushButton::clicked, this, &GifRecordSession::cancel);
    layout->addWidget(m_cancelBtn);

    auto* outer = new QVBoxLayout(m_barWidget);
    outer->setContentsMargins(kGifCapsuleShadowMargin, kGifCapsuleShadowMargin,
                              kGifCapsuleShadowMargin, kGifCapsuleShadowMargin);
    outer->addWidget(container);

    auto applyBarTheme = [this, statusDot]() {
        if (!m_barWidget) return;
        const bool isDark = ThemeManager::instance().isDarkMode();
        const QString text = isDark ? QStringLiteral("#F2F2F5") : QStringLiteral("#1A1A1A");
        const QString primary = isDark ? QStringLiteral("#4C91FF") : QStringLiteral("#3482FF");
        const QString primaryHover = isDark ? QStringLiteral("#3A82F6") : QStringLiteral("#2270F0");
        const QString danger = isDark ? QStringLiteral("#F25C58") : QStringLiteral("#E53935");
        const QString dangerHover = isDark ? QStringLiteral("#E04844") : QStringLiteral("#D32F2F");
        const QString neutralBg = isDark ? QStringLiteral("#262629") : QStringLiteral("#F0F0F3");
        const QString neutralHover = isDark ? QStringLiteral("#323236") : QStringLiteral("#E5E5EA");
        const QString neutralIcon = isDark ? QStringLiteral("#E4E4EA") : QStringLiteral("#333338");

        m_barWidget->setStyleSheet(QStringLiteral(
            "QWidget#barContainer { background: transparent; border: none; }"
            "QLabel#statusLabel {"
            "  color: %1; font-family: \"MiSans\", \"Segoe UI Variable\", \"Segoe UI\", \"Microsoft YaHei UI\", sans-serif;"
            "  font-size: 12px; font-weight: 600; margin-right: 4px;"
            "}"
            "QPushButton#recBtn {"
            "  background-color: %2; color: #FFFFFF; border: none; border-radius: 12px;"
            "  padding: 5px 14px; font-family: \"MiSans\", \"Segoe UI Variable\", \"Segoe UI\", \"Microsoft YaHei UI\", sans-serif;"
            "  font-size: 12px; font-weight: 600;"
            "}"
            "QPushButton#recBtn:hover { background-color: %3; }"
            "QPushButton#stopBtn {"
            "  background-color: %4; color: #FFFFFF; border: none; border-radius: 12px;"
            "  padding: 5px 14px; font-family: \"MiSans\", \"Segoe UI Variable\", \"Segoe UI\", \"Microsoft YaHei UI\", sans-serif;"
            "  font-size: 12px; font-weight: 600;"
            "}"
            "QPushButton#stopBtn:hover { background-color: %5; }"
            "QPushButton#cancelBtn {"
            "  background-color: %6; color: %7; border: none; border-radius: 12px;"
            "  padding: 5px 12px; font-family: \"MiSans\", \"Segoe UI Variable\", \"Segoe UI\", \"Microsoft YaHei UI\", sans-serif;"
            "  font-size: 12px; font-weight: 600;"
            "}"
            "QPushButton#cancelBtn:hover { background-color: %8; }"
        ).arg(text, danger, dangerHover, primary, primaryHover, neutralBg, neutralIcon, neutralHover));

        const qreal dpr = qMax(qreal(1.0), m_barWidget->devicePixelRatioF());
        m_recordBtn->setIcon(makeRecordDotIcon(Qt::white, dpr));
        m_stopBtn->setIcon(SvgIconHelper::createIcon(QStringLiteral(":/icons/ui/ui_stop.svg"), QSize(14, 14), Qt::white, dpr));
        m_cancelBtn->setIcon(SvgIconHelper::createIcon(QStringLiteral(":/icons/toolbar/tool_cancel.svg"), QSize(14, 14), QColor(neutralIcon), dpr));
        statusDot->update();
        m_barWidget->update();
    };
    applyBarTheme();
    connect(&ThemeManager::instance(), &ThemeManager::themeChanged, m_barWidget, applyBarTheme);

    // 10fps 高质量帧率定时器 (每 100ms 捕获一帧)
    m_frameTimer = new QTimer(this);
    m_frameTimer->setInterval(100);
    connect(m_frameTimer, &QTimer::timeout, this, &GifRecordSession::onFrameSampleTick);
}

GifRecordSession::~GifRecordSession()
{
    if (m_outlineFrame) { m_outlineFrame->close(); delete m_outlineFrame; }
    if (m_barWidget) { m_barWidget->close(); delete m_barWidget; }
}

void GifRecordSession::start(const QRect& captureRect, const QRect& physicalRect)
{
    m_captureRect = captureRect.normalized();
    m_physicalRect = physicalRect.isNull() ? QRect() : physicalRect.normalized();
    m_isActive = true;
    m_isRecording = false;
    m_recordedFrames.clear();

    m_outlineFrame->setOutlineRect(m_captureRect);
    m_outlineFrame->setRecordingState(false);
    m_outlineFrame->show();
    m_outlineFrame->raise();

    m_statusLabel->setText(QStringLiteral("录制区域: %1×%2").arg(m_captureRect.width()).arg(m_captureRect.height()));
    if (auto* dot = static_cast<StatusDotWidget*>(m_barWidget->findChild<QWidget*>(QStringLiteral("statusDot")))) {
        dot->setRecording(false);
    }
    m_recordBtn->show();
    m_stopBtn->hide();

    m_barWidget->adjustSize();

    int barX = m_captureRect.center().x() - m_barWidget->width() / 2;
    int barY = m_captureRect.bottom() + 12;

    // 控制条应限制在「视口所在屏幕」内，避免多屏下被钳到另一块屏
    QScreen* ownerScreen = ScreenCapturer::screenAtPhysical(
        m_physicalRect.isNull() ? m_captureRect : m_physicalRect);
    const QRect screenGeom = ownerScreen ? ownerScreen->geometry() : QRect(0, 0, 1920, 1080);

    if (barY + m_barWidget->height() > screenGeom.bottom() - 10) {
        barY = m_captureRect.top() - m_barWidget->height() - 12;
    }
    barX = qBound(10, barX, screenGeom.right() - m_barWidget->width() - 10);
    barY = qBound(10, barY, screenGeom.bottom() - m_barWidget->height() - 10);

    m_barWidget->move(barX, barY);
    m_barWidget->show();
    m_barWidget->raise();
}

void GifRecordSession::startRecording()
{
    if (!m_isActive || m_isRecording) return;
    m_isRecording = true;
    m_recordedFrames.clear();

    m_outlineFrame->setRecordingState(true);
    if (auto* dot = static_cast<StatusDotWidget*>(m_barWidget->findChild<QWidget*>(QStringLiteral("statusDot")))) {
        dot->setRecording(true);
    }
    m_recordBtn->hide();
    m_stopBtn->show();
    m_barWidget->adjustSize();

    m_recordElapsedTimer.start();
    m_frameTimer->start();
    updateTimerDisplay();
}

void GifRecordSession::onFrameSampleTick()
{
    if (!m_isRecording) return;

    // 采样目标屏幕：按物理视口判定所属屏幕 (兼容混合缩放多屏)
    const QRect sampleRect = m_physicalRect.isNull() ? m_captureRect : m_physicalRect;
    QScreen* screen = ScreenCapturer::screenAtPhysical(sampleRect);
    if (!screen) screen = QGuiApplication::primaryScreen();
    if (!screen) return;

    // grabWindow 的 x/y/w/h 均为「该屏幕的逻辑坐标」，且相对该屏幕原点
    const QRect screenGeom = screen->geometry();
    const qreal sdpr = screen->devicePixelRatio();
    const int lx = static_cast<int>(std::round((sampleRect.x() - screenGeom.x()) / sdpr));
    const int ly = static_cast<int>(std::round((sampleRect.y() - screenGeom.y()) / sdpr));
    const int lw = static_cast<int>(std::round(sampleRect.width() / sdpr));
    const int lh = static_cast<int>(std::round(sampleRect.height() / sdpr));
    if (lw <= 0 || lh <= 0) return;

    QPixmap pix = screen->grabWindow(0, lx, ly, lw, lh);
    if (!pix.isNull()) {
        m_recordedFrames.push_back(pix.toImage());
    }

    updateTimerDisplay();

    // 安全限制：最多连续录制 500 帧 (约 50 秒)，避免内存溢出
    if (m_recordedFrames.size() >= 500) {
        stopAndSave();
    }
}

void GifRecordSession::updateTimerDisplay()
{
    int secs = static_cast<int>(m_recordElapsedTimer.elapsed() / 1000);
    int mins = secs / 60;
    secs = secs % 60;
    m_statusLabel->setText(QString("录制中 %1:%2 (%3帧)")
                           .arg(mins, 2, 10, QChar('0'))
                           .arg(secs, 2, 10, QChar('0'))
                           .arg(m_recordedFrames.size()));
}

void GifRecordSession::stopAndSave()
{
    if (!m_isActive) return;
    m_frameTimer->stop();
    m_isRecording = false;
    m_isActive = false;

    m_outlineFrame->hide();
    m_barWidget->hide();

    if (m_recordedFrames.empty()) {
        emit cancelled();
        return;
    }

    const QString defaultName = QString("Scrshot_Record_%1.gif").arg(QDateTime::currentDateTime().toString("yyyyMMdd_hhmmss"));

    // 统一保存策略：已配置自定义目录则直接落盘, 否则弹窗并记忆上次位置
    const SaveHelper::Result res = SaveHelper::save(
        nullptr, defaultName, QStringLiteral("保存 GIF 动图"), QStringLiteral("GIF 动画图像 (*.gif)"),
        [this](const QString& filePath) {
            return encodeMultiFrameGif(filePath, m_recordedFrames, 10);
        });

    if (res.saved) {
        // 自动保存已由 Toast 提示, 手动选择时保留原有的完成提示
        if (!res.autoSaved) {
            QMessageBox::information(nullptr, QStringLiteral("GIF 录屏完成"),
                                     QStringLiteral("GIF 动图已成功录制并导出！\n文件路径: %1\n共录制: %2 帧")
                                         .arg(res.filePath).arg(m_recordedFrames.size()));
        }
        emit finished(res.filePath);
    } else {
        emit cancelled();
    }
}

void GifRecordSession::cancel()
{
    if (m_frameTimer) m_frameTimer->stop();
    m_isRecording = false;
    m_isActive = false;
    m_recordedFrames.clear();

    if (m_outlineFrame) m_outlineFrame->hide();
    if (m_barWidget) m_barWidget->hide();

    emit cancelled();
}
