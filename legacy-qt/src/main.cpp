#include <QApplication>
#include <QDebug>
#include <QKeySequence>
#include <QMessageBox>
#include <QSystemTrayIcon>
#include <QMenu>
#include <QAction>
#include <QDialog>
#include <QLabel>
#include <QPushButton>
#include <QVBoxLayout>
#include <QHBoxLayout>
#include <QFrame>
#include <QScreen>
#include <QCursor>
#include <QColor>
#include <QSettings>
#include <QFile>
#include <QClipboard>
#include <QPainter>
#include <QPainterPath>
#include <QLinearGradient>
#include <QFont>
#include <QDir>
#include <QFileInfo>
#include <QDateTime>
#include <QStandardPaths>
#include <QMutex>
#include <QTimer>
#include <QPointer>
#include "core/hotkey_config.h"
#include "core/screen_capturer.h"
#include "core/theme_manager.h"
#include "core/app_settings.h"
#include "core/startup_manager.h"
#include "core/network/network_proxy_manager.h"
#include "core/update/update_manager.h"
#include "platform/hotkey_manager.h"
#include "ui/overlay/snipping_overlay.h"
#include "ui/pin/pin_manager.h"
#include "ui/settings/hotkey_settings_dialog.h"
#include "ui/plugin/plugin_market_dialog.h"
#include "ui/update/update_dialog.h"
#include "ui/common/svg_icon_helper.h"

#ifdef Q_OS_WIN
#include <windows.h>
#endif

// 获取应用程序图标 (QRC 内置资源 -> 外部资源目录 -> 动态内存矢量绘制保底)
static QIcon getApplicationIcon()
{
    // 1. 优先从 Qt 二进制内嵌资源读取 (不受任何工作目录或外部路径影响)
    if (QFile::exists(":/icons/app_icon_256.png")) {
        return QIcon(":/icons/app_icon_256.png");
    }
    if (QFile::exists(":/icons/app.ico")) {
        return QIcon(":/icons/app.ico");
    }

    // 2. 尝试从可执行文件所在目录读取外部资源
    QString appDir = QCoreApplication::applicationDirPath();
    QStringList candidates = {
        appDir + "/resources/app_icon_256.png",
        appDir + "/resources/app.ico",
        "resources/app_icon_256.png",
        "resources/app.ico"
    };
    for (const auto& path : candidates) {
        if (QFile::exists(path)) {
            return QIcon(path);
        }
    }

    // 3. 终极保底：内存矢量动态绘制应用图标（Scrshot 几何 S + 星芒）
    const int s = 64;
    QPixmap fallback(s, s);
    fallback.fill(Qt::transparent);
    {
        QPainter p(&fallback);
        p.setRenderHint(QPainter::Antialiasing, true);

        QLinearGradient grad(0, 0, 0, s);
        grad.setColorAt(0.0, QColor(74, 148, 255));
        grad.setColorAt(1.0, QColor(26, 84, 214));
        p.setBrush(grad);
        p.setPen(QPen(QColor(255, 255, 255, 110), 0.8));
        p.drawRoundedRect(2, 2, s - 4, s - 4, 15, 15);

        QPainterPath path;
        path.moveTo(43, 21);
        path.lineTo(21, 21);
        path.lineTo(21, 33);
        path.lineTo(43, 33);
        path.lineTo(43, 45);
        path.lineTo(21, 45);
        QPen pen(Qt::white, 4.5, Qt::SolidLine, Qt::RoundCap, Qt::RoundJoin);
        p.setPen(pen);
        p.setBrush(Qt::NoBrush);
        p.drawPath(path);

        QPolygonF star;
        star << QPointF(50.6, 8.6) << QPointF(52.4, 13.4) << QPointF(57.2, 15.2)
             << QPointF(52.4, 17.0) << QPointF(50.6, 21.8) << QPointF(48.8, 17.0)
             << QPointF(44.0, 15.2) << QPointF(48.8, 13.4);
        p.setPen(Qt::NoPen);
        p.setBrush(Qt::white);
        p.drawPolygon(star);
    }
    return QIcon(fallback);
}

/**
 * @brief 安装轻量级日志处理器
 *
 * Scrshot 是 GUI 程序 (WIN32 子系统)，qDebug 默认只输出到调试器，
 * 用户无法查看。这里把日志写入程序目录下的 logs\scrshot.log
 * (便携模式，不写系统目录)，便于排查多屏混合缩放、截屏错位等问题。
 *
 * 注意：日志文件对象故意使用「故意泄漏」的裸指针，避免静态析构顺序问题
 * (静态 QFile 在退出时被析构，而此时仍可能有 qDebug 输出 → 写已析构对象)。
 */
static void installFileLogger()
{
    static QFile* logFile = new QFile;   // 故意泄漏，避免退出期析构顺序问题
    static QMutex* logMutex = new QMutex;
    static bool* enabled = new bool(false);
    static QtMessageHandler prevHandler = nullptr;

    const QString logPath = portableLogPath();
    if (logPath.isEmpty()) return;

    // 超过 2MB 时轮转为 .log.1，避免日志无限增长同时保留上一份历史
    QFileInfo fi(logPath);
    if (fi.exists() && fi.size() > 2 * 1024 * 1024) {
        const QString oldPath = logPath + QStringLiteral(".1");
        QFile::remove(oldPath);
        QFile::rename(logPath, oldPath);
    }

    logFile->setFileName(logPath);
    if (!logFile->open(QIODevice::WriteOnly | QIODevice::Append | QIODevice::Text)) {
        return;
    }
    *enabled = true;

    prevHandler = qInstallMessageHandler([](QtMsgType type, const QMessageLogContext& context, const QString& msg) {
        // 保留原有处理 (输出到调试器 / stderr)，避免丢失开发者调试信息
        if (prevHandler) {
            prevHandler(type, context, msg);
        }
        if (!*enabled) return;

        const char* level = "INFO";
        switch (type) {
            case QtDebugMsg:    level = "DEBUG"; break;
            case QtInfoMsg:     level = "INFO";  break;
            case QtWarningMsg:  level = "WARN";  break;
            case QtCriticalMsg: level = "CRIT";  break;
            case QtFatalMsg:    level = "FATAL"; break;
        }

        QString source;
        if (context.file) {
            source = QStringLiteral(" (%1:%2)")
                         .arg(QString::fromUtf8(context.file))
                         .arg(context.line);
        }

        QMutexLocker locker(logMutex);
        const QString line = QStringLiteral("[%1] %2: %3%4\n")
                                 .arg(QDateTime::currentDateTime().toString(QStringLiteral("yyyy-MM-dd HH:mm:ss.zzz")),
                                      QString::fromLatin1(level), msg, source);
        logFile->write(line.toUtf8());
        logFile->flush();
    });
}

int main(int argc, char *argv[])
{
    bool hasSilentArg = false;
    for (int i = 1; i < argc; ++i) {
        if (!argv[i]) continue;
        const QByteArray arg = QByteArray(argv[i]).trimmed();
        if (arg.compare("--silent", Qt::CaseInsensitive) == 0 ||
            arg.compare("-s", Qt::CaseInsensitive) == 0) {
            hasSilentArg = true;
            break;
        }
    }

#ifdef Q_OS_WIN
    // 声明 Windows Per-Monitor DPI Aware V2，彻底消除系统二次位图拉伸造成的模糊
    SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);

    // 单实例互斥锁，禁止重复点击启动多个后台进程
    HANDLE hMutex = CreateMutexW(nullptr, TRUE, L"Scrshot_SingleInstance_Mutex_Unique");
    if (GetLastError() == ERROR_ALREADY_EXISTS) {
        if (hMutex) CloseHandle(hMutex);
        if (hasSilentArg) {
            return 0;
        }
        MessageBoxW(nullptr,
            L"Scrshot 已经在后台运行中！\n可在任务栏右下角托盘图标中操作，或使用预设快捷键截屏。",
            L"Scrshot",
            MB_OK | MB_ICONINFORMATION | MB_TOPMOST);
        return 0;
    }
#endif

    // 启用高 DPI 缩放支持与整数缩放策略
    QGuiApplication::setHighDpiScaleFactorRoundingPolicy(
        Qt::HighDpiScaleFactorRoundingPolicy::PassThrough
    );

    QApplication app(argc, argv);
    QApplication::setEffectEnabled(Qt::UI_AnimateCombo, false);
    QApplication::setEffectEnabled(Qt::UI_AnimateMenu, false);
    QApplication::setEffectEnabled(Qt::UI_FadeMenu, false);
    QApplication::setEffectEnabled(Qt::UI_AnimateTooltip, false);
    QApplication::setEffectEnabled(Qt::UI_FadeTooltip, false);
    ThemeManager::installGlobalRoundedPopupFix(&app);
    app.setApplicationName("Scrshot");
    app.setApplicationDisplayName("Scrshot 截贴图工具");
    app.setOrganizationName("Scrshot");
#ifdef SCRSHOT_VERSION
    app.setApplicationVersion(SCRSHOT_VERSION);
#else
    app.setApplicationVersion("1.3.2");
#endif
    app.setQuitOnLastWindowClosed(false);

    // 安装文件日志 (GUI 程序无法看到控制台输出)
    installFileLogger();

    // 若已启用开机自启，同步最新可执行文件路径与静默参数（未启用时零写入）
    StartupManager::instance().syncAutoStartCommandIfEnabled();
    const bool silentStart = hasSilentArg || StartupManager::instance().isSilentStartEnabled();
    qDebug() << "[Scrshot] 启动模式:" << (silentStart ? "静默启动" : "常规启动");

    // 启动时打印显示器物理布局，便于排查多屏混合缩放问题
    {
#ifdef SCRSHOT_VERSION
        const QString scrshotVersion = QStringLiteral(SCRSHOT_VERSION);
#else
        const QString scrshotVersion = QStringLiteral("dev");
#endif
        const auto screens = QGuiApplication::screens();
        qDebug() << "[Scrshot] 版本" << scrshotVersion << "显示器数量:" << screens.size();
        for (auto* sc : screens) {
            const QRect g = sc->geometry();
            const qreal dpr = sc->devicePixelRatio();
            qDebug() << "   - " << sc->name()
                     << "逻辑几何=(" << g.x() << "," << g.y() << " " << g.width() << "x" << g.height() << ")"
                     << "DPR=" << dpr
                     << "物理矩形=(" << g.x() << "," << g.y() << " "
                     << qRound(g.width() * dpr) << "x" << qRound(g.height() * dpr) << ")";
        }
        qDebug() << "[Scrshot] 物理虚拟桌面:" << ScreenCapturer::physicalVirtualGeometry();
    }

    // 全局集中初始化网络代理 (覆盖插件市场与公式云端识别)
    NetworkProxyManager::instance().apply();

    // 4K / 高 DPI 屏幕全真抗锯齿字体渲染策略 (优先 MiSans，回退至系统现代无衬线字体)
    QFont appFont;
    appFont.setFamilies({
        QStringLiteral("MiSans"),
        QStringLiteral("Segoe UI Variable"),
        QStringLiteral("Segoe UI"),
        QStringLiteral("Microsoft YaHei UI")
    });
    appFont.setPointSize(9);
    appFont.setWeight(QFont::Normal);
    appFont.setStyleStrategy(static_cast<QFont::StyleStrategy>(QFont::PreferAntialias | QFont::PreferQuality));
    app.setFont(appFont);

    QIcon appIcon = getApplicationIcon();
    app.setWindowIcon(appIcon);

    // 初始化快捷键配置
    HotkeyConfig::instance().load();
    const auto& currentConfig = HotkeyConfig::instance().data();

    // 创建系统托盘图标
    QSystemTrayIcon trayIcon(appIcon, &app);
    trayIcon.setIcon(appIcon);
    trayIcon.setVisible(true);

    QMenu trayMenu;
    ThemeManager::polishRoundedPopup(&trayMenu);
    auto* snipAction = trayMenu.addAction(QStringLiteral("开始截屏"));
    auto* fullScreenAction = trayMenu.addAction(QStringLiteral("一键全屏截图"));
    auto* pinAction = trayMenu.addAction(QStringLiteral("桌面贴图"));
    trayMenu.addSeparator();
    auto* pluginAction = trayMenu.addAction(QStringLiteral("插件中心..."));
    auto* updateAction = trayMenu.addAction(QStringLiteral("检查更新..."));
    auto* settingsAction = trayMenu.addAction(QStringLiteral("设置..."));
    auto* aboutAction = trayMenu.addAction(QStringLiteral("关于 Scrshot..."));
    trayMenu.addSeparator();
    auto* quitAction = trayMenu.addAction(QStringLiteral("退出 Scrshot"));

    QAction* allTrayActions[] = {
        snipAction, fullScreenAction, pinAction, pluginAction, updateAction,
        settingsAction, aboutAction, quitAction
    };
    for (QAction* act : allTrayActions) {
        act->setIconVisibleInMenu(true);
    }

    auto updateTrayStyle = [&trayMenu, snipAction, fullScreenAction, pinAction,
                            pluginAction, updateAction, settingsAction,
                            aboutAction, quitAction]() {
        const bool isDark = ThemeManager::instance().isDarkMode();
        trayMenu.setStyleSheet(ThemeManager::instance().getTrayMenuStyle());

        QScreen* activeScreen = QGuiApplication::screenAt(QCursor::pos());
        if (!activeScreen) activeScreen = QGuiApplication::primaryScreen();
        const qreal dpr = activeScreen ? qMax(qreal(1.0), activeScreen->devicePixelRatio()) : qreal(1.0);

        const QSize iconSize(16, 16);
        const QColor normalColor = isDark ? QColor(QStringLiteral("#E4E4EA")) : QColor(QStringLiteral("#333338"));
        const QColor activeColor = isDark ? QColor(QStringLiteral("#7DB4FF")) : QColor(QStringLiteral("#1D66DB"));
        const QColor dangerColor = isDark ? QColor(QStringLiteral("#F25C58")) : QColor(QStringLiteral("#E53935"));

        snipAction->setIcon(SvgIconHelper::createMenuIcon(QStringLiteral(":/icons/ui/ui_snip.svg"), iconSize, normalColor, activeColor, dpr));
        fullScreenAction->setIcon(SvgIconHelper::createMenuIcon(QStringLiteral(":/icons/ui/ui_fullscreen.svg"), iconSize, normalColor, activeColor, dpr));
        pinAction->setIcon(SvgIconHelper::createMenuIcon(QStringLiteral(":/icons/toolbar/tool_pin.svg"), iconSize, normalColor, activeColor, dpr));
        pluginAction->setIcon(SvgIconHelper::createMenuIcon(QStringLiteral(":/icons/ui/ui_plugin.svg"), iconSize, normalColor, activeColor, dpr));
        updateAction->setIcon(SvgIconHelper::createMenuIcon(QStringLiteral(":/icons/ui/ui_update.svg"), iconSize, normalColor, activeColor, dpr));
        settingsAction->setIcon(SvgIconHelper::createMenuIcon(QStringLiteral(":/icons/ui/ui_settings.svg"), iconSize, normalColor, activeColor, dpr));
        aboutAction->setIcon(SvgIconHelper::createMenuIcon(QStringLiteral(":/icons/ui/ui_info.svg"), iconSize, normalColor, activeColor, dpr));
        quitAction->setIcon(SvgIconHelper::createMenuIcon(QStringLiteral(":/icons/ui/ui_quit.svg"), iconSize, normalColor, dangerColor, dpr));
    };
    static bool g_trayHasUpdateBadge = false;
    static QString g_trayPendingVersion;

    auto applyTrayBadgeIcon = [&appIcon, &trayIcon]() {
        QPixmap base = appIcon.pixmap(QSize(32, 32));
        if (!g_trayHasUpdateBadge) {
            trayIcon.setIcon(QIcon(base));
            return;
        }
        QPixmap composed(base.size());
        composed.fill(Qt::transparent);
        {
            QPainter p(&composed);
            p.setRenderHint(QPainter::Antialiasing, true);
            p.drawPixmap(0, 0, base);
            // 右上角小红点（白边保证深浅任务栏都清晰）
            p.setBrush(QColor(QStringLiteral("#FF3B30")));
            p.setPen(QPen(Qt::white, 1.5));
            p.drawEllipse(QRectF(20, 2, 10, 10));
        }
        trayIcon.setIcon(QIcon(composed));
    };
    applyTrayBadgeIcon();

    auto updateTrayStyleWithBadge = [&, applyTrayBadgeIcon]() {
        updateTrayStyle();
        if (g_trayHasUpdateBadge && !g_trayPendingVersion.isEmpty()) {
            updateAction->setText(QStringLiteral("检查更新 (有新版本 v%1)").arg(g_trayPendingVersion));
            trayIcon.setToolTip(QStringLiteral("Scrshot 截贴图工具 — 发现新版本 v%1，点击查看").arg(g_trayPendingVersion));
        } else {
            updateAction->setText(QStringLiteral("检查更新..."));
        }
        applyTrayBadgeIcon();
    };
    updateTrayStyleWithBadge();
    QObject::connect(&ThemeManager::instance(), &ThemeManager::themeChanged, &trayMenu, updateTrayStyleWithBadge);
    QObject::connect(&trayMenu, &QMenu::aboutToShow, &trayMenu, updateTrayStyleWithBadge);

    auto doClipboardPin = [&trayIcon]() {
        if (SnippingOverlay::instance().isVisible() && SnippingOverlay::instance().hasValidSelection()) {
            SnippingOverlay::instance().triggerPinAction();
            return;
        }

        QClipboard* clipboard = QApplication::clipboard();
        QPixmap pix = clipboard->pixmap();
        if (!pix.isNull() && pix.width() > 0 && pix.height() > 0) {
            QPoint cursorPos = QCursor::pos();
            int w = static_cast<int>(pix.width() / pix.devicePixelRatio());
            int h = static_cast<int>(pix.height() / pix.devicePixelRatio());
            QRect targetRect(cursorPos.x() - w / 2, cursorPos.y() - h / 2, w, h);
            PinManager::instance().createPin(pix, targetRect);
        } else {
            trayIcon.showMessage("贴图提示", "剪贴板中未检测到有效图像数据，请先截图或复制图片。", QSystemTrayIcon::Information, 2000);
        }
    };

    QObject::connect(snipAction, &QAction::triggered, []() {
        SnippingOverlay::instance().startSnipping();
    });

    QObject::connect(fullScreenAction, &QAction::triggered, []() {
        SnippingOverlay::instance().startFullScreenCapture();
    });

    QObject::connect(pinAction, &QAction::triggered, doClipboardPin);

    QObject::connect(pluginAction, &QAction::triggered, []() {
        static PluginMarketDialog* marketDlg = nullptr;
        if (!marketDlg) {
            marketDlg = new PluginMarketDialog();
        }
        marketDlg->show();
        marketDlg->raise();
        marketDlg->activateWindow();
    });

    QObject::connect(quitAction, &QAction::triggered, &app, &QApplication::quit);

    trayIcon.setContextMenu(&trayMenu);

    // 单击托盘图标直接触发截图
    QObject::connect(&trayIcon, &QSystemTrayIcon::activated, [](QSystemTrayIcon::ActivationReason reason) {
        if (reason == QSystemTrayIcon::Trigger || reason == QSystemTrayIcon::DoubleClick) {
            SnippingOverlay::instance().startSnipping();
        }
    });

    trayIcon.show();

    // 动态全局热键管理变量
    static int g_snipHotkeyId = 0;
    static int g_pinHotkeyId = 0;
    static int g_fullScreenHotkeyId = 0;

    auto registerAllGlobalHotkeys = [&]() {
        const auto& c = HotkeyConfig::instance().data();
        QStringList failedHotkeys;

        // 1. 全局截屏热键
        if (g_snipHotkeyId != 0) {
            HotkeyManager::instance().unregisterHotkey(g_snipHotkeyId);
            g_snipHotkeyId = 0;
        }
        if (!c.globalSnipping.trimmed().isEmpty()) {
            g_snipHotkeyId = HotkeyManager::instance().registerHotkey(QKeySequence(c.globalSnipping), []() {
                qDebug() << "[Scrshot] 捕获全局热键唤醒截屏";
                SnippingOverlay::instance().startSnipping();
            });
            if (g_snipHotkeyId == 0) {
                qWarning() << "[Scrshot] 全局截屏热键注册失败:" << c.globalSnipping;
                failedHotkeys << c.globalSnipping;
            }
        }

        // 2. 全局贴图热键
        if (g_pinHotkeyId != 0) {
            HotkeyManager::instance().unregisterHotkey(g_pinHotkeyId);
            g_pinHotkeyId = 0;
        }
        if (!c.globalPin.trimmed().isEmpty()) {
            g_pinHotkeyId = HotkeyManager::instance().registerHotkey(QKeySequence(c.globalPin), doClipboardPin);
            if (g_pinHotkeyId == 0) {
                qWarning() << "[Scrshot] 全局贴图热键注册失败:" << c.globalPin;
                failedHotkeys << c.globalPin;
            }
        }

        // 3. 全局一键全屏热键
        if (g_fullScreenHotkeyId != 0) {
            HotkeyManager::instance().unregisterHotkey(g_fullScreenHotkeyId);
            g_fullScreenHotkeyId = 0;
        }
        if (!c.globalFullScreen.trimmed().isEmpty()) {
            g_fullScreenHotkeyId = HotkeyManager::instance().registerHotkey(QKeySequence(c.globalFullScreen), []() {
                qDebug() << "[Scrshot] 捕获全局热键启动一键全屏截图";
                SnippingOverlay::instance().startFullScreenCapture();
            });
            if (g_fullScreenHotkeyId == 0) {
                qWarning() << "[Scrshot] 全局全屏热键注册失败:" << c.globalFullScreen;
                failedHotkeys << c.globalFullScreen;
            }
        }

        // 更新托盘与动作提示
        snipAction->setText(c.globalSnipping.isEmpty() ? "开始截屏" : QString("开始截屏 (%1)").arg(c.globalSnipping));
        pinAction->setText(c.globalPin.isEmpty() ? "桌面贴图" : QString("桌面贴图 (%1)").arg(c.globalPin));
        fullScreenAction->setText(c.globalFullScreen.isEmpty() ? "一键全屏截图" : QString("一键全屏截图 (%1)").arg(c.globalFullScreen));
        trayIcon.setToolTip(QString("Scrshot 截贴图工具\n截屏: %1 | 全屏: %2 | 贴图: %3").arg(
            c.globalSnipping.isEmpty() ? "未设置" : c.globalSnipping,
            c.globalFullScreen.isEmpty() ? "未设置" : c.globalFullScreen,
            c.globalPin.isEmpty() ? "未设置" : c.globalPin
        ));
 
        if (!failedHotkeys.isEmpty()) {
            trayIcon.showMessage(QStringLiteral("热键注册失败"),
                QStringLiteral("以下快捷键已被其他程序占用：%1\n请打开「设置」更换后重试。").arg(failedHotkeys.join(QStringLiteral("、"))),
                QSystemTrayIcon::Warning, 5000);
        }
    };

    // 初始注册全局热键
    registerAllGlobalHotkeys();

    // 监听快捷键配置变动
    QObject::connect(&HotkeyConfig::instance(), &HotkeyConfig::configChanged, [&]() {
        registerAllGlobalHotkeys();
    });


    // 软件自动更新检查与升级联动
    static UpdateInfo g_pendingUpdateInfo;
    static bool g_hasPendingUpdate = false;

    auto showPendingUpdateDialog = []() {
        if (!g_hasPendingUpdate) return;
        static QPointer<UpdateDialog> updateDlg;
        if (!updateDlg) {
            updateDlg = new UpdateDialog(g_pendingUpdateInfo);
            updateDlg->setAttribute(Qt::WA_DeleteOnClose, true);
            QObject::connect(updateDlg.data(), &QDialog::finished, updateDlg.data(), &QObject::deleteLater);
        }
        updateDlg->setWindowState((updateDlg->windowState() & ~Qt::WindowMinimized) | Qt::WindowActive);
        updateDlg->show();
        updateDlg->raise();
        updateDlg->activateWindow();
    };

    QObject::connect(&UpdateManager::instance(), &UpdateManager::updateAvailable,
                     [&](const UpdateInfo& info, bool silent) {
        g_pendingUpdateInfo = info;
        g_hasPendingUpdate = true;
        // 有新版本不弹窗、不弹气泡：仅在托盘图标右上角标小红点，并更新菜单文字
        g_trayHasUpdateBadge = true;
        g_trayPendingVersion = info.version;
        updateTrayStyleWithBadge();
        if (!silent) {
            // 用户主动点击「检查更新」时才打开更新详情窗口
            showPendingUpdateDialog();
        }
    });

    QObject::connect(&UpdateManager::instance(), &UpdateManager::noUpdateAvailable,
                     [&](bool silent) {
        g_hasPendingUpdate = false;
        g_trayHasUpdateBadge = false;
        g_trayPendingVersion.clear();
        updateTrayStyleWithBadge();
        if (!silent) {
            QMessageBox::information(nullptr, QStringLiteral("检查更新"),
                QStringLiteral("当前已是最新版本 (v%1)！无需更新。").arg(QCoreApplication::applicationVersion()));
        }
    });

    QObject::connect(&UpdateManager::instance(), &UpdateManager::checkFailed,
                     [](const QString& errorMsg, bool silent) {
        if (!silent) {
            QMessageBox::warning(nullptr, QStringLiteral("检查更新失败"),
                QStringLiteral("检查更新失败: %1\n\n请检查网络连接或在设置中配置自定义代理后再试。").arg(errorMsg));
        }
    });

    QObject::connect(updateAction, &QAction::triggered, [&, showPendingUpdateDialog]() {
        if (g_hasPendingUpdate) {
            showPendingUpdateDialog();
        } else {
            UpdateManager::instance().checkForUpdates(false);
        }
    });

    // 快捷键设置对话框联动（非模态单例，避免模态循环阻塞截屏遮罩输入）
    QObject::connect(settingsAction, &QAction::triggered, []() {
        static QPointer<HotkeySettingsDialog> settingsDlg;
        if (!settingsDlg) {
            settingsDlg = new HotkeySettingsDialog();
            settingsDlg->setAttribute(Qt::WA_DeleteOnClose, true);
            QObject::connect(settingsDlg.data(), &QDialog::finished, settingsDlg.data(), &QObject::deleteLater);
        }
        settingsDlg->setWindowState((settingsDlg->windowState() & ~Qt::WindowMinimized) | Qt::WindowActive);
        settingsDlg->show();
        settingsDlg->raise();
        settingsDlg->activateWindow();
    });

    // 关于与许可协议对话框 (Miuix 卡片布局，零 Emoji，非模态单例)
    QObject::connect(aboutAction, &QAction::triggered, [appIcon]() {
        static QPointer<QDialog> aboutDlg;
        if (!aboutDlg) {
            aboutDlg = new QDialog();
            aboutDlg->setAttribute(Qt::WA_DeleteOnClose, true);
            QObject::connect(aboutDlg.data(), &QDialog::finished, aboutDlg.data(), &QObject::deleteLater);
            aboutDlg->setWindowTitle(QStringLiteral("关于 Scrshot"));
            aboutDlg->setWindowFlags(aboutDlg->windowFlags() & ~Qt::WindowContextHelpButtonHint);
            aboutDlg->setFixedWidth(400);
            ThemeManager::installDarkTitleBar(aboutDlg.data());

            auto* root = new QVBoxLayout(aboutDlg.data());
            root->setContentsMargins(20, 20, 20, 20);
            root->setSpacing(14);

            auto* card = new QFrame(aboutDlg.data());
            card->setObjectName(QStringLiteral("aboutCard"));
            auto* cardLayout = new QVBoxLayout(card);
            cardLayout->setContentsMargins(20, 20, 20, 20);
            cardLayout->setSpacing(12);

            auto* headerRow = new QHBoxLayout();
            headerRow->setSpacing(14);
            auto* iconLabel = new QLabel(card);
            const qreal dpr = qMax(qreal(1.0), aboutDlg->devicePixelRatioF());
            QPixmap iconPix = appIcon.pixmap(QSize(48, 48), dpr);
            iconPix.setDevicePixelRatio(dpr);
            iconLabel->setPixmap(iconPix);
            iconLabel->setFixedSize(48, 48);
            headerRow->addWidget(iconLabel);

            auto* titleCol = new QVBoxLayout();
            titleCol->setSpacing(4);
            auto* titleRow = new QHBoxLayout();
            titleRow->setSpacing(8);
            auto* nameLabel = new QLabel(QStringLiteral("Scrshot"), card);
            nameLabel->setObjectName(QStringLiteral("aboutTitle"));
            auto* versionBadge = new QLabel(QStringLiteral("v%1").arg(QCoreApplication::applicationVersion()), card);
            versionBadge->setObjectName(QStringLiteral("versionBadge"));
            titleRow->addWidget(nameLabel);
            titleRow->addWidget(versionBadge);
            titleRow->addStretch();
            titleCol->addLayout(titleRow);

            auto* descLabel = new QLabel(QStringLiteral("轻量、低延迟的 Windows 截贴图与离线 OCR 工具"), card);
            descLabel->setObjectName(QStringLiteral("aboutSub"));
            descLabel->setWordWrap(true);
            titleCol->addWidget(descLabel);
            headerRow->addLayout(titleCol, 1);
            cardLayout->addLayout(headerRow);

            auto* divider = new QFrame(card);
            divider->setObjectName(QStringLiteral("aboutDivider"));
            divider->setFixedHeight(1);
            cardLayout->addWidget(divider);

            auto* tipsTitle = new QLabel(QStringLiteral("本地优先"), card);
            tipsTitle->setObjectName(QStringLiteral("aboutSection"));
            cardLayout->addWidget(tipsTitle);

            auto* tipsLabel = new QLabel(QStringLiteral("截图、标注与 OCR 全程在本机完成，不上传任何屏幕内容。"), card);
            tipsLabel->setObjectName(QStringLiteral("aboutBody"));
            tipsLabel->setWordWrap(true);
            cardLayout->addWidget(tipsLabel);

            auto* divider2 = new QFrame(card);
            divider2->setObjectName(QStringLiteral("aboutDivider"));
            divider2->setFixedHeight(1);
            cardLayout->addWidget(divider2);

            auto* licenseLabel = new QLabel(
                QStringLiteral("开源许可协议：<b>MIT License</b><br/>Copyright &copy; 2026 Scrshot. All rights reserved."),
                card);
            licenseLabel->setObjectName(QStringLiteral("aboutMeta"));
            cardLayout->addWidget(licenseLabel);

            root->addWidget(card);

            auto* btnRow = new QHBoxLayout();
            btnRow->addStretch();
            auto* okBtn = new QPushButton(QStringLiteral("确定"), aboutDlg.data());
            okBtn->setObjectName(QStringLiteral("aboutOkBtn"));
            okBtn->setDefault(true);
            okBtn->setAccessibleName(QStringLiteral("确定"));
            okBtn->setCursor(Qt::PointingHandCursor);
            okBtn->setFixedSize(96, 36);
            QObject::connect(okBtn, &QPushButton::clicked, aboutDlg.data(), &QDialog::accept);
            btnRow->addWidget(okBtn);
            root->addLayout(btnRow);

            QPointer<QDialog> dlgPtr = aboutDlg;
            auto applyAboutTheme = [dlgPtr]() {
                if (!dlgPtr) return;
                const bool isDark = ThemeManager::instance().isDarkMode();
                const QString canvas = isDark ? QStringLiteral("#0D0D0F") : QStringLiteral("#F7F7F7");
                const QString cardBg = isDark ? QStringLiteral("#1C1C1E") : QStringLiteral("#FFFFFF");
                const QString border = isDark ? QStringLiteral("#2C2C30") : QStringLiteral("#EAEAEF");
                const QString text = isDark ? QStringLiteral("#F2F2F5") : QStringLiteral("#1A1A1A");
                const QString sub = isDark ? QStringLiteral("#A0A0A8") : QStringLiteral("#666666");
                const QString meta = isDark ? QStringLiteral("#8E8E98") : QStringLiteral("#737373");
                const QString primary = isDark ? QStringLiteral("#4C91FF") : QStringLiteral("#3482FF");
                const QString primaryHover = isDark ? QStringLiteral("#3A82F6") : QStringLiteral("#2270F0");
                const QString softBg = isDark ? QStringLiteral("#1A2B48") : QStringLiteral("#EBF3FF");
                const QString softText = isDark ? QStringLiteral("#7DB4FF") : QStringLiteral("#1D66DB");

                const QString surfaceCss = QStringLiteral(
                    "QDialog { background-color: %1; font-family: \"MiSans\", \"Segoe UI Variable\", \"Segoe UI\", \"Microsoft YaHei UI\", sans-serif; }"
                    "QFrame#aboutCard { background-color: %2; border: 1px solid %3; border-radius: 16px; }"
                    "QFrame#aboutDivider { background-color: %3; border: none; }"
                    "QLabel#aboutTitle { color: %4; font-size: 18px; font-weight: 700; }"
                    "QLabel#aboutSub { color: %5; font-size: 12px; font-weight: 400; }"
                    "QLabel#aboutSection { color: %4; font-size: 13px; font-weight: 600; }"
                    "QLabel#aboutBody { color: %5; font-size: 13px; font-weight: 400; }"
                    "QLabel#aboutMeta { color: %6; font-size: 12px; font-weight: 400; }"
                ).arg(canvas, cardBg, border, text, sub, meta);
                const QString accentCss = QStringLiteral(
                    "QLabel#versionBadge { background-color: %1; color: %2; border-radius: 8px; padding: 2px 8px; font-size: 11px; font-weight: 600; }"
                    "QPushButton#aboutOkBtn { background-color: %3; color: #FFFFFF; border: none; border-radius: 10px; font-size: 13px; font-weight: 600; }"
                    "QPushButton#aboutOkBtn:hover { background-color: %4; }"
                ).arg(softBg, softText, primary, primaryHover);
                dlgPtr->setStyleSheet(surfaceCss + accentCss);
            };
            applyAboutTheme();
            QObject::connect(&ThemeManager::instance(), &ThemeManager::themeChanged, dlgPtr.data(), applyAboutTheme);
        }

        aboutDlg->setWindowState((aboutDlg->windowState() & ~Qt::WindowMinimized) | Qt::WindowActive);
        aboutDlg->show();
        aboutDlg->raise();
        aboutDlg->activateWindow();
    });


    // 启动 3.5 秒后在后台静默检查一次更新（可在设置中关闭）
    QTimer::singleShot(3500, []() {
        if (UpdateManager::instance().autoCheckOnStartup()) {
            qDebug() << "[Scrshot] 触发启动静默检查更新";
            UpdateManager::instance().checkForUpdates(true);
        }
    });

    // 弹出启动气泡提示（静默启动时不弹出）
    if (!silentStart) {
        trayIcon.showMessage("Scrshot 已启动",
            QString("截屏快捷键: %1，贴图快捷键: %2\n可在托盘右键个性化自定义快捷键。")
            .arg(currentConfig.globalSnipping, currentConfig.globalPin),
            QSystemTrayIcon::Information, 3000);
    }

    qDebug() << "[Scrshot] 应用程序初始化成功，当前截屏快捷键:" << currentConfig.globalSnipping
             << "贴图快捷键:" << currentConfig.globalPin;

    // 监听截图完成事件
    QObject::connect(&SnippingOverlay::instance(), &SnippingOverlay::snippingFinished,
                     [](const QPixmap& pixmap, const QRect& region) {
        qDebug() << "[Scrshot] 截图完成，已写入系统剪贴板! 选区:" << region
                 << "尺寸:" << pixmap.size();
    });

    // 监听贴图请求事件 (将选区及其标注转为独立置顶 Pin 窗口)
    QObject::connect(&SnippingOverlay::instance(), &SnippingOverlay::pinRequested,
                     [](const QPixmap& pixmap, const QRect& screenPos) {
        qDebug() << "[Scrshot] 收到贴图请求，创建独立 PinWindow 置顶贴图，物理位置:" << screenPos;
        PinManager::instance().createPin(pixmap, screenPos);
    });

    // 监听截图取消事件
    QObject::connect(&SnippingOverlay::instance(), &SnippingOverlay::snippingCancelled, []() {
        qDebug() << "[Scrshot] 截图已取消";
    });

    int ret = app.exec();

#ifdef Q_OS_WIN
    if (hMutex) {
        ReleaseMutex(hMutex);
        CloseHandle(hMutex);
    }
#endif

    return ret;
}
