#pragma once

#include <QBuffer>
#include <QColor>
#include <QDebug>
#include <QFile>
#include <QHash>
#include <QIcon>
#include <QImage>
#include <QImageReader>
#include <QPixmap>
#include <QSet>
#include <QSize>
#include <QString>
#include <algorithm>
#include <cmath>

/**
 * @brief 高 DPI 像素对齐 SVG 图标光栅化工具 (纯头文件，复用 qsvg.dll imageformats 插件)
 *
 * 运行时将 SVG 中的 `currentColor` 替换为目标主题/状态色，再按实际物理像素尺寸
 * 直接光栅化并设置 devicePixelRatio，彻底消除高/低 DPI 下的模糊与非整数缩放糊边。
 */
namespace SvgIconHelper {

inline QByteArray loadRawSvg(const QString& qrcPath)
{
    static QHash<QString, QByteArray> s_rawCache;
    auto it = s_rawCache.constFind(qrcPath);
    if (it != s_rawCache.constEnd()) {
        return it.value();
    }

    QFile file(qrcPath);
    if (!file.open(QIODevice::ReadOnly)) {
        return QByteArray();
    }
    const QByteArray bytes = file.readAll();
    s_rawCache.insert(qrcPath, bytes);
    return bytes;
}

inline QPixmap renderPixmap(const QString& qrcPath, const QSize& logicalSize,
                            const QColor& color, qreal dpr = 1.0)
{
    const qreal safeDpr = (std::max)(qreal(1.0), dpr);
    const int physW = (std::max)(1, static_cast<int>(std::round(logicalSize.width() * safeDpr)));
    const int physH = (std::max)(1, static_cast<int>(std::round(logicalSize.height() * safeDpr)));

    const QString cacheKey = QStringLiteral("%1|%2|%3x%4|%5")
        .arg(qrcPath)
        .arg(QString::number(color.rgba(), 16))
        .arg(physW)
        .arg(physH)
        .arg(QString::number(safeDpr, 'f', 3));

    static QHash<QString, QPixmap> s_pixmapCache;
    auto cached = s_pixmapCache.constFind(cacheKey);
    if (cached != s_pixmapCache.constEnd()) {
        return cached.value();
    }

    QByteArray svgBytes = loadRawSvg(qrcPath);
    if (!svgBytes.isEmpty()) {
        svgBytes.replace("currentColor", color.name(QColor::HexRgb).toUtf8());

        QBuffer buffer(&svgBytes);
        if (buffer.open(QIODevice::ReadOnly)) {
            QImageReader reader(&buffer, "svg");
            reader.setScaledSize(QSize(physW, physH));
            const QImage img = reader.read();
            if (!img.isNull()) {
                QPixmap pix = QPixmap::fromImage(img);
                pix.setDevicePixelRatio(safeDpr);
                s_pixmapCache.insert(cacheKey, pix);
                return pix;
            }
        }
    }

    static QSet<QString> s_warnedPaths;
    if (!s_warnedPaths.contains(qrcPath)) {
        s_warnedPaths.insert(qrcPath);
        qWarning() << "[SvgIconHelper] SVG 光栅化失败，回退至 QIcon:" << qrcPath;
    }

    return QIcon(qrcPath).pixmap(logicalSize);
}

inline QIcon createIcon(const QString& qrcPath, const QSize& logicalSize,
                        const QColor& color, qreal dpr = 1.0)
{
    QIcon icon;
    icon.addPixmap(renderPixmap(qrcPath, logicalSize, color, 1.0));
    icon.addPixmap(renderPixmap(qrcPath, logicalSize, color, 2.0));

    const qreal safeDpr = (std::max)(qreal(1.0), dpr);
    if (std::abs(safeDpr - 1.0) > 0.01 && std::abs(safeDpr - 2.0) > 0.01) {
        icon.addPixmap(renderPixmap(qrcPath, logicalSize, color, safeDpr));
    }
    return icon;
}

inline QIcon createMenuIcon(const QString& qrcPath, const QSize& logicalSize,
                            const QColor& normalColor, const QColor& activeColor,
                            qreal dpr = 1.0)
{
    auto addState = [&](QIcon& icon, const QColor& color, QIcon::Mode mode) {
        icon.addPixmap(renderPixmap(qrcPath, logicalSize, color, 1.0), mode);
        icon.addPixmap(renderPixmap(qrcPath, logicalSize, color, 2.0), mode);

        const qreal safeDpr = (std::max)(qreal(1.0), dpr);
        if (std::abs(safeDpr - 1.0) > 0.01 && std::abs(safeDpr - 2.0) > 0.01) {
            icon.addPixmap(renderPixmap(qrcPath, logicalSize, color, safeDpr), mode);
        }
    };

    QIcon icon;
    addState(icon, normalColor, QIcon::Normal);
    addState(icon, activeColor, QIcon::Active);
    addState(icon, activeColor, QIcon::Selected);
    return icon;
}

} // namespace SvgIconHelper
