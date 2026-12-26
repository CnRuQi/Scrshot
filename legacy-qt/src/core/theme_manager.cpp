#include "theme_manager.h"
#include "app_settings.h"
#include <QAbstractItemView>
#include <QComboBox>
#include <QDir>
#include <QEvent>
#include <QFile>
#include <QFrame>
#include <QGuiApplication>
#include <QMenu>
#include <QPalette>
#include <QSaveFile>
#include <QSettings>
#include <QStandardPaths>
#include <QWidget>

#ifdef Q_OS_WIN
#include <windows.h>
#include <dwmapi.h>
#endif

namespace {

struct MiuixPalette {
    QLatin1StringView canvas;
    QLatin1StringView card;
    QLatin1StringView cardBorder;
    QLatin1StringView control;
    QLatin1StringView controlHover;
    QLatin1StringView controlBorder;
    QLatin1StringView divider;
    QLatin1StringView textPrimary;
    QLatin1StringView textSecondary;
    QLatin1StringView textTertiary;
    QLatin1StringView primary;
    QLatin1StringView primaryHover;
    QLatin1StringView primaryPressed;
    QLatin1StringView primarySoft;
    QLatin1StringView primarySoftText;
    QLatin1StringView success;
    QLatin1StringView successSoft;
    QLatin1StringView warning;
    QLatin1StringView warningSoft;
    QLatin1StringView danger;
    QLatin1StringView dangerSoft;
    QLatin1StringView chevronUrl;
    QLatin1StringView scrollHandle;
    QLatin1StringView scrollHandleHover;
};

constexpr QLatin1StringView kFontStack(
    "\"MiSans\", \"Segoe UI Variable\", \"Segoe UI\", \"Microsoft YaHei UI\", sans-serif");
constexpr QLatin1StringView kMonoStack(
    "\"Cascadia Code\", \"Consolas\", \"Segoe UI\", monospace");

#ifdef Q_OS_WIN
void disableDwmWindowRounding(QWidget* w)
{
    if (!w || !w->testAttribute(Qt::WA_WState_Created)) return;
    HWND hwnd = reinterpret_cast<HWND>(w->internalWinId());
    if (!hwnd) return;
    // DWMWA_WINDOW_CORNER_PREFERENCE = 33, DWMWCP_DONOTROUND = 1
    const DWORD pref = 1;
    DwmSetWindowAttribute(hwnd, 33, &pref, sizeof(pref));
}
#endif

class GlobalRoundedPopupFilter : public QObject
{
public:
    explicit GlobalRoundedPopupFilter(QObject* parent = nullptr) : QObject(parent) {}

protected:
    bool eventFilter(QObject* obj, QEvent* event) override
    {
        auto* w = qobject_cast<QWidget*>(obj);
        if (!w) return QObject::eventFilter(obj, event);

        const QEvent::Type t = event->type();
        if (t == QEvent::Polish || t == QEvent::StyleChange) {
            if (qobject_cast<QMenu*>(w)) {
                ThemeManager::polishRoundedPopup(w);
            } else if (w->inherits("QComboBoxPrivateContainer")) {
                if (auto* cb = qobject_cast<QComboBox*>(w->parentWidget())) {
                    ThemeManager::polishComboBoxPopup(cb);
                } else {
                    ThemeManager::polishRoundedPopup(w);
                }
            } else if (w->inherits("QTipLabel")) {
                ThemeManager::polishRoundedPopup(w);
            }
        } else if (t == QEvent::Show || t == QEvent::WinIdChange) {
            if (w->property("scrshot_rounded_popup_polished").toBool()) {
                if (w->graphicsEffect()) {
                    w->setGraphicsEffect(nullptr);
                }
#ifdef Q_OS_WIN
                disableDwmWindowRounding(w);
#endif
            }
        }
        return QObject::eventFilter(obj, event);
    }
};

const MiuixPalette& paletteFor(bool dark)
{
    static const MiuixPalette kLight = {
        QLatin1StringView("#F7F7F7"), // canvas
        QLatin1StringView("#FFFFFF"), // card
        QLatin1StringView("#EAEAEF"), // cardBorder
        QLatin1StringView("#F0F0F3"), // control
        QLatin1StringView("#E5E5EA"), // controlHover
        QLatin1StringView("#D4D4DC"), // controlBorder
        QLatin1StringView("#EBEBEF"), // divider
        QLatin1StringView("#1A1A1A"), // textPrimary
        QLatin1StringView("#666666"), // textSecondary
        QLatin1StringView("#737373"), // textTertiary
        QLatin1StringView("#3482FF"), // primary
        QLatin1StringView("#2270F0"), // primaryHover
        QLatin1StringView("#185ED6"), // primaryPressed
        QLatin1StringView("#EBF3FF"), // primarySoft
        QLatin1StringView("#1D66DB"), // primarySoftText
        QLatin1StringView("#1AAD6E"), // success
        QLatin1StringView("#E8F8F0"), // successSoft
        QLatin1StringView("#E88B00"), // warning
        QLatin1StringView("#FFF4E5"), // warningSoft
        QLatin1StringView("#E53935"), // danger
        QLatin1StringView("#FDECEC"), // dangerSoft
        QLatin1StringView(":/icons/chevron_down_light.svg"),
        QLatin1StringView("#D4D4DC"), // scrollHandle
        QLatin1StringView("#AEAEB6")  // scrollHandleHover
    };
    static const MiuixPalette kDark = {
        QLatin1StringView("#0D0D0F"), // canvas
        QLatin1StringView("#1C1C1E"), // card
        QLatin1StringView("#2C2C30"), // cardBorder
        QLatin1StringView("#262629"), // control
        QLatin1StringView("#323236"), // controlHover
        QLatin1StringView("#48484E"), // controlBorder (>=3:1 contrast)
        QLatin1StringView("#2C2C30"), // divider
        QLatin1StringView("#F2F2F5"), // textPrimary
        QLatin1StringView("#A0A0A8"), // textSecondary
        QLatin1StringView("#8E8E98"), // textTertiary
        QLatin1StringView("#4C91FF"), // primary
        QLatin1StringView("#3A82F6"), // primaryHover
        QLatin1StringView("#256CE0"), // primaryPressed
        QLatin1StringView("#1A2B48"), // primarySoft
        QLatin1StringView("#7DB4FF"), // primarySoftText
        QLatin1StringView("#34C782"), // success
        QLatin1StringView("#133325"), // successSoft
        QLatin1StringView("#F5A623"), // warning
        QLatin1StringView("#362812"), // warningSoft
        QLatin1StringView("#F25C58"), // danger
        QLatin1StringView("#3A1B1C"), // dangerSoft
        QLatin1StringView(":/icons/chevron_down_dark.svg"),
        QLatin1StringView("#48484E"), // scrollHandle
        QLatin1StringView("#63636B")  // scrollHandleHover
    };
    return dark ? kDark : kLight;
}

// QSvgRenderer does not inherit CSS currentColor in QSS image: url(...).
// Materialize :/icons/ui/ui_check.svg once with stroke="#FFFFFF" so checked indicators stay crisp white.
QString whiteCheckmarkUrl()
{
    static QString s_cachedUrl;
    if (!s_cachedUrl.isEmpty() && QFile::exists(s_cachedUrl)) {
        return s_cachedUrl;
    }

    QFile src(QStringLiteral(":/icons/ui/ui_check.svg"));
    if (src.open(QIODevice::ReadOnly)) {
        QByteArray svgBytes = src.readAll();
        svgBytes.replace("currentColor", "#FFFFFF");
        const QString tempDir = QStandardPaths::writableLocation(QStandardPaths::TempLocation);
        const QString outPath = QDir(tempDir).filePath(QStringLiteral("scrshot_miuix_check_white.svg"));

        bool needsWrite = true;
        QFile existing(outPath);
        if (existing.exists() && existing.open(QIODevice::ReadOnly)) {
            if (existing.readAll() == svgBytes) {
                needsWrite = false;
            }
            existing.close();
        }
        if (needsWrite) {
            QSaveFile out(outPath);
            if (out.open(QIODevice::WriteOnly)) {
                out.write(svgBytes);
                if (!out.commit()) {
                    return QStringLiteral(":/icons/checkmark_white.png");
                }
            } else {
                return QStringLiteral(":/icons/checkmark_white.png");
            }
        }
        s_cachedUrl = QDir::fromNativeSeparators(outPath);
        return s_cachedUrl;
    }

    return QStringLiteral(":/icons/checkmark_white.png");
}

QString buildMenuQss(const MiuixPalette& p)
{
    return QStringLiteral(
               "QMenu { background-color: %1; color: %2; border: 1px solid %3; "
               "border-radius: 14px; padding: 6px; font-family: %4; }"
               "QMenu::icon { padding-left: 8px; padding-right: 4px; }"
               "QMenu::item { height: 36px; padding: 0px 20px 0px 12px; margin: 1px 0px; "
               "border-radius: 10px; font-size: 13px; font-weight: 400; color: %2; "
               "background-color: transparent; }"
               "QMenu::item:selected { background-color: %5; color: %6; }"
               "QMenu::item:disabled { color: %7; background-color: transparent; }"
               "QMenu::separator { height: 1px; background-color: %8; margin: 5px 10px; }")
        .arg(p.card, p.textPrimary, p.controlBorder, kFontStack,
             p.primarySoft, p.primarySoftText, p.textTertiary, p.divider);
}

QString buildScrollbarQss(const MiuixPalette& p)
{
    return QStringLiteral(
               "QScrollBar:vertical { background: transparent; width: 5px; margin: 4px 1px 4px 0px; border-radius: 2px; }"
               "QScrollBar::handle:vertical { background-color: %1; min-height: 32px; border-radius: 2px; }"
               "QScrollBar::handle:vertical:hover { background-color: %2; }"
               "QScrollBar::add-line:vertical, QScrollBar::sub-line:vertical { height: 0px; background: none; border: none; }"
               "QScrollBar::add-page:vertical, QScrollBar::sub-page:vertical { background: none; }"
               "QScrollBar:horizontal { background: transparent; height: 5px; margin: 0px 4px 1px 4px; border-radius: 2px; }"
               "QScrollBar::handle:horizontal { background-color: %1; min-width: 32px; border-radius: 2px; }"
               "QScrollBar::handle:horizontal:hover { background-color: %2; }"
               "QScrollBar::add-line:horizontal, QScrollBar::sub-line:horizontal { width: 0px; background: none; border: none; }"
               "QScrollBar::add-page:horizontal, QScrollBar::sub-page:horizontal { background: none; }")
        .arg(p.scrollHandle, p.scrollHandleHover);
}

QString buildComboBoxQss(const MiuixPalette& p)
{
    return QStringLiteral(
               "QComboBox { background-color: %1; color: %2; border: 1px solid %3; "
               "border-radius: 10px; padding: 5px 30px 5px 12px; font-size: 13px; "
               "font-weight: 400; min-height: 24px; }"
               "QComboBox:hover { background-color: %4; border-color: %3; }"
               "QComboBox:focus { background-color: %5; border-color: %6; }"
               "QComboBox::drop-down { subcontrol-origin: padding; subcontrol-position: top right; "
               "width: 28px; border: none; background: transparent; }"
               "QComboBox::down-arrow { image: url(%7); width: 12px; height: 12px; }"
               "QComboBoxPrivateContainer, QFrame#scrshotComboPopup { background-color: transparent; border: none; }"
               "QComboBox QAbstractItemView { background-color: %5; color: %2; "
               "border: 1px solid %3; border-radius: 12px; padding: 4px; outline: none; "
               "selection-background-color: %8; selection-color: %9; }"
               "QComboBox QAbstractItemView::item { background-color: transparent; color: %2; "
               "min-height: 30px; padding: 4px 10px; border-radius: 8px; }"
               "QComboBox QAbstractItemView::item:hover { background-color: %4; color: %2; }"
               "QComboBox QAbstractItemView::item:selected { background-color: %8; color: %9; }")
        .arg(p.control, p.textPrimary, p.controlBorder, p.controlHover,
             p.card, p.primary, p.chevronUrl, p.primarySoft, p.primarySoftText);
}

QString buildToolTipQss(const MiuixPalette& p)
{
    return QStringLiteral(
               "QToolTip { background-color: %1; color: %2; border: 1px solid %3; "
               "border-radius: 8px; padding: 5px 10px; font-family: %4; font-size: 12px; }")
        .arg(p.card, p.textPrimary, p.controlBorder, kFontStack);
}

} // namespace

ThemeManager::ThemeManager(QObject* parent)
    : QObject(parent)
{
    // 从用户配置读取
    QSettings& settings = appSettings();
    const QString modeStr = settings.value("Theme/Mode", "Auto").toString();
    if (modeStr == "Light") {
        m_themeMode = ThemeMode::Light;
    } else if (modeStr == "Dark") {
        m_themeMode = ThemeMode::Dark;
    } else {
        m_themeMode = ThemeMode::Auto;
    }
}

ThemeManager& ThemeManager::instance()
{
    static ThemeManager mgr;
    return mgr;
}

void ThemeManager::setThemeMode(ThemeMode mode)
{
    if (m_themeMode != mode) {
        m_themeMode = mode;
        QSettings& settings = appSettings();
        const QString str = (mode == ThemeMode::Light) ? "Light" :
                            (mode == ThemeMode::Dark)  ? "Dark" : "Auto";
        settings.setValue("Theme/Mode", str);
        emit themeChanged(isDarkMode());
    }
}

bool ThemeManager::isDarkMode() const
{
    if (m_themeMode == ThemeMode::Light) return false;
    if (m_themeMode == ThemeMode::Dark)  return true;
    return detectSystemIsDark();
}

bool ThemeManager::detectSystemIsDark() const
{
#ifdef Q_OS_WIN
    // 查询 Windows 注册表判断当前系统是否为浅色应用模式
    HKEY hKey;
    if (RegOpenKeyExW(HKEY_CURRENT_USER,
                      L"Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize",
                      0, KEY_READ, &hKey) == ERROR_SUCCESS) {
        DWORD value = 1;
        DWORD size = sizeof(value);
        if (RegQueryValueExW(hKey, L"AppsUseLightTheme", nullptr, nullptr,
                             reinterpret_cast<LPBYTE>(&value), &size) == ERROR_SUCCESS) {
            RegCloseKey(hKey);
            return (value == 0); // 0 为深色，1 为浅色
        }
        RegCloseKey(hKey);
    }
#endif

    // 回退机制：根据 Qt 系统调色板亮度判定
    return QGuiApplication::palette().color(QPalette::Window).lightness() < 128;
}

QString ThemeManager::getTrayMenuStyle() const
{
    return buildMenuQss(paletteFor(isDarkMode()));
}

QString ThemeManager::getPinMenuStyle() const
{
    return buildMenuQss(paletteFor(isDarkMode()));
}

QString ThemeManager::getFloatingToolbarStyle() const
{
    const MiuixPalette& p = paletteFor(isDarkMode());
    return QStringLiteral(
               "QWidget { background-color: %1; border: 1px solid %2; border-radius: 12px; font-family: %3; }")
        .arg(p.card, p.cardBorder, kFontStack);
}

QString ThemeManager::getSettingsDialogStyle() const
{
    const bool dark = isDarkMode();
    const MiuixPalette& p = paletteFor(dark);
    const QString checkUrl = whiteCheckmarkUrl();

    QString qss = QStringLiteral(
                      "QDialog { background-color: %1; color: %2; font-family: %3; }"
                      "QLabel { color: %2; font-size: 13px; font-weight: 400; }"
                      "QLabel#dialogHeaderTitle { font-size: 18px; font-weight: 700; color: %2; }"
                      "QLabel#dialogHeaderSubtitle { font-size: 12px; font-weight: 400; color: %4; }"
                      "QLabel#sectionTitle { font-size: 13px; font-weight: 600; color: %2; }"
                      "QLabel#cardTitle { color: %5; font-size: 13px; font-weight: 600; }"
                      "QLabel#rowDesc { color: %4; font-size: 12px; font-weight: 400; }"
                      "QTabWidget::pane { border: none; background: transparent; top: 0px; }"
                      "QTabBar { background-color: transparent; qproperty-drawBase: 0; }"
                      "QTabBar::tab { background-color: transparent; color: %4; font-size: 13px; font-weight: 600; "
                      "padding: 7px 16px; margin-right: 6px; border: none; border-radius: 14px; }"
                      "QTabBar::tab:selected { background-color: %6; color: %5; }"
                      "QTabBar::tab:hover:!selected { background-color: %7; color: %2; }"
                      "QScrollArea { border: none; background-color: transparent; }"
                      "QScrollArea > QWidget > QWidget { background-color: transparent; }"
                      "#settingsCard { background-color: %8; border: 1px solid %9; border-radius: 16px; }"
                      "#settingsCard:hover { border-color: %10; }"
                      "#settingIconBadge { background-color: %6; border: none; border-radius: 10px; "
                      "min-width: 36px; max-width: 36px; min-height: 36px; max-height: 36px; }"
                      "#settingRowTitle { font-size: 13px; font-weight: 600; color: %2; }")
                      .arg(p.canvas, p.textPrimary, kFontStack, p.textSecondary,
                           p.primarySoftText, p.primarySoft, p.controlHover,
                           p.card, p.cardBorder, p.controlBorder);

    qss += QStringLiteral(
               "QLineEdit, QKeySequenceEdit { background-color: %1; color: %2; "
               "border: 1px solid %3; border-radius: 10px; padding: 6px 12px; "
               "font-size: 13px; min-height: 22px; }"
               "QKeySequenceEdit { font-weight: 600; }"
               "QLineEdit:hover, QKeySequenceEdit:hover { background-color: %4; }"
               "QLineEdit:focus, QKeySequenceEdit:focus { background-color: %5; border-color: %6; }"
               "QCheckBox { color: %2; font-size: 13px; font-weight: 400; spacing: 10px; }"
               "QCheckBox::indicator { width: 18px; height: 18px; border: 1px solid %3; "
               "border-radius: 6px; background-color: %1; }"
               "QCheckBox::indicator:hover { border-color: %6; }"
               "QCheckBox::indicator:checked { background-color: %6; border-color: %6; image: url(\"%7\"); }")
               .arg(p.control, p.textPrimary, p.controlBorder, p.controlHover,
                    p.card, p.primary, checkUrl);

    qss += QStringLiteral(
               "QPushButton { background-color: %1; color: %2; border: 1px solid %3; "
               "border-radius: 10px; padding: 6px 16px; font-size: 12px; font-weight: 600; min-height: 22px; }"
               "QPushButton:hover { background-color: %4; color: %2; }"
               "QPushButton#cardActionBtn, QPushButton#testProxyBtn, QPushButton#saveBtn "
               "{ background-color: %5; color: #FFFFFF; border: 1px solid %5; border-radius: 10px; "
               "padding: 6px 18px; font-size: 12px; font-weight: 600; min-height: 24px; }"
               "QPushButton#cardActionBtn:hover, QPushButton#testProxyBtn:hover, QPushButton#saveBtn:hover "
               "{ background-color: %6; border-color: %6; }"
               "QPushButton#cardActionBtn:pressed, QPushButton#testProxyBtn:pressed, QPushButton#saveBtn:pressed "
               "{ background-color: %7; border-color: %7; }"
               "QPushButton#cardActionBtn:disabled, QPushButton#testProxyBtn:disabled, QPushButton#saveBtn:disabled "
               "{ background-color: %1; color: %8; border-color: %3; }"
               "QPushButton#cancelBtn { background-color: %1; border: 1px solid %3; color: %2; "
               "min-height: 24px; padding: 6px 18px; font-weight: 600; }"
               "QPushButton#cancelBtn:hover { background-color: %4; color: %2; }"
               "QPushButton#resetBtn { background-color: transparent; border: none; color: %9; "
               "min-height: 24px; padding: 6px 12px; border-radius: 10px; }"
               "QPushButton#resetBtn:hover { background-color: %4; color: %2; }"
               "QPushButton#clearBtn { background-color: transparent; border: none; color: %8; "
               "border-radius: 8px; padding: 2px; }"
               "QPushButton#clearBtn:hover { background-color: %10; color: %11; }"
               "QPushButton:focus { border: 2px solid %5; }")
               .arg(p.control, p.textPrimary, p.cardBorder, p.controlHover,
                    p.primary, p.primaryHover, p.primaryPressed, p.textTertiary,
                    p.textSecondary, p.dangerSoft, p.danger);

    qss += buildComboBoxQss(p);
    qss += buildScrollbarQss(p);
    qss += buildToolTipQss(p);
    return qss;
}

QString ThemeManager::getOcrDialogStyle() const
{
    const MiuixPalette& p = paletteFor(isDarkMode());
    QString qss = QStringLiteral(
                      "QDialog { background-color: %1; color: %2; font-family: %3; }"
                      "QLabel { color: %2; font-size: 12px; font-weight: 400; }"
                      "QLabel#sectionTitle { color: %2; font-size: 13px; font-weight: 600; }"
                      "QSplitter::handle { background-color: %4; width: 2px; border-radius: 1px; }"
                      "QSplitter::handle:hover { background-color: %5; }"
                      "QScrollArea { background-color: %6; border: 1px solid %7; border-radius: 16px; }"
                      "QPlainTextEdit { background-color: %6; color: %2; border: 1px solid %7; "
                      "border-radius: 14px; padding: 10px 14px; font-family: %3; font-size: 13px; "
                      "selection-background-color: %8; selection-color: %9; }"
                      "QPlainTextEdit:focus { border-color: %5; }"
                      "QPushButton { background-color: %10; color: %2; border: 1px solid %7; "
                      "border-radius: 10px; padding: 6px 14px; font-size: 12px; font-weight: 600; }"
                      "QPushButton:hover { background-color: %11; color: %2; }"
                      "QPushButton:checked { background-color: %8; color: %9; border-color: %5; font-weight: 600; }"
                      "QPushButton:focus { border: 2px solid %5; }")
                      .arg(p.canvas, p.textPrimary, kFontStack, p.divider, p.primary,
                           p.card, p.cardBorder, p.primarySoft, p.primarySoftText,
                           p.control, p.controlHover);

    qss += buildComboBoxQss(p);
    qss += buildScrollbarQss(p);
    qss += buildToolTipQss(p);
    return qss;
}

QString ThemeManager::getFormulaDialogStyle() const
{
    const bool dark = isDarkMode();
    const MiuixPalette& p = paletteFor(dark);
    const QLatin1StringView codeText = dark ? p.primarySoftText : p.textPrimary;

    QString qss = QStringLiteral(
                      "QDialog { background-color: %1; color: %2; font-family: %3; }"
                      "QLabel { color: %2; font-size: 12px; font-weight: 400; }"
                      "QLabel#sectionTitle { color: %2; font-size: 13px; font-weight: 600; }"
                      "QSplitter::handle { background-color: %4; height: 2px; width: 2px; border-radius: 1px; }"
                      "QSplitter::handle:hover { background-color: %5; }"
                      "QScrollArea { background-color: %6; border: 1px solid %7; border-radius: 16px; }"
                      "QPlainTextEdit { background-color: %6; color: %8; border: 1px solid %7; "
                      "border-radius: 14px; padding: 10px 14px; font-family: %9; font-size: 13px; "
                      "selection-background-color: %10; selection-color: %11; }"
                      "QPlainTextEdit:focus { border-color: %5; }"
                      "QPushButton { background-color: %12; color: %2; border: 1px solid %7; "
                      "border-radius: 10px; padding: 6px 14px; font-size: 12px; font-weight: 600; }"
                      "QPushButton:hover { background-color: %13; color: %2; }"
                      "QPushButton:pressed { background-color: %4; }"
                      "QPushButton#wordBtn { background-color: %5; border: 1px solid %5; "
                      "color: #FFFFFF; font-weight: 600; }"
                      "QPushButton#wordBtn:hover { background-color: %14; border-color: %14; }"
                      "QPushButton#wordBtn:pressed { background-color: %15; border-color: %15; }"
                      "QPushButton:focus { border: 2px solid %5; }")
                      .arg(p.canvas, p.textPrimary, kFontStack, p.divider, p.primary,
                           p.card, p.cardBorder, codeText, kMonoStack,
                           p.primarySoft, p.primarySoftText, p.control, p.controlHover,
                           p.primaryHover, p.primaryPressed);

    qss += buildComboBoxQss(p);
    qss += buildScrollbarQss(p);
    qss += buildToolTipQss(p);
    return qss;
}

QString ThemeManager::getPluginMarketStyle() const
{
    const MiuixPalette& p = paletteFor(isDarkMode());
    QString qss = QStringLiteral(
                      "QDialog { background-color: %1; color: %2; font-family: %3; }"
                      "QLabel { color: %2; font-size: 13px; font-weight: 400; }"
                      "QLabel#marketTitle { font-size: 18px; font-weight: 700; color: %2; }"
                      "QLabel#marketHint { font-size: 12px; font-weight: 400; color: %4; }"
                      "QLabel#sectionTitle { font-size: 13px; font-weight: 600; color: %2; }"
                      "QFrame#marketSeparator { background-color: %5; max-height: 1px; border: none; }"
                      "#pluginCard { background-color: %6; border: 1px solid %7; border-radius: 16px; }"
                      "QLineEdit { background-color: %8; border: 1px solid %9; border-radius: 10px; "
                      "padding: 6px 12px; font-size: 13px; color: %2; }"
                      "QLineEdit:hover { background-color: %10; }"
                      "QLineEdit:focus { border-color: %11; background-color: %6; }"
                      "QScrollArea { border: none; background-color: transparent; }"
                      "QScrollArea > QWidget > QWidget { background-color: transparent; }"
                      "QProgressBar { background-color: %8; border: none; border-radius: 4px; }"
                      "QProgressBar::chunk { background-color: %11; border-radius: 4px; }"
                      "QPushButton { background-color: %8; color: %2; border: 1px solid %7; "
                      "border-radius: 10px; padding: 6px 14px; font-size: 12px; font-weight: 600; min-height: 22px; }"
                      "QPushButton:hover { background-color: %10; color: %2; }"
                      "QPushButton:checked { background-color: %12; color: %13; border-color: %11; }"
                      "QPushButton#marketPrimaryBtn { background-color: %11; border: 1px solid %11; "
                      "color: #FFFFFF; font-weight: 600; }"
                      "QPushButton#marketPrimaryBtn:hover { background-color: %14; border-color: %14; }"
                      "QPushButton#marketPrimaryBtn:pressed { background-color: %15; border-color: %15; }"
                      "QPushButton:focus { border: 2px solid %11; }")
                      .arg(p.canvas, p.textPrimary, kFontStack, p.textTertiary, p.divider,
                           p.card, p.cardBorder, p.control, p.controlBorder, p.controlHover,
                           p.primary, p.primarySoft, p.primarySoftText, p.primaryHover, p.primaryPressed);

    qss += buildComboBoxQss(p);
    qss += buildScrollbarQss(p);
    qss += buildToolTipQss(p);
    return qss;
}


#ifdef Q_OS_WIN
// 内部：标题栏主题跟随器 (在窗口显示 / 句柄重建时自动重刷 DWM 标题栏颜色)
class TitleBarThemeWatcher : public QObject
{
public:
    explicit TitleBarThemeWatcher(QWidget* target) : QObject(target), m_target(target) {}

protected:
    bool eventFilter(QObject* obj, QEvent* event) override
    {
        if (event->type() == QEvent::Show || event->type() == QEvent::WinIdChange) {
            ThemeManager::applyDarkTitleBar(m_target);
        }
        return QObject::eventFilter(obj, event);
    }

private:
    QWidget* m_target = nullptr;
};
#endif

void ThemeManager::applyDarkTitleBar(QWidget* widget)
{
#ifdef Q_OS_WIN
    if (!widget) return;
    HWND hwnd = reinterpret_cast<HWND>(widget->winId());
    if (!hwnd) return;

    const bool dark = instance().isDarkMode();

    // 1) 沉浸式深色模式 (Windows 10 20H2+ = 19, Windows 11 = 20)
    const BOOL enabled = dark ? TRUE : FALSE;
    DwmSetWindowAttribute(hwnd, 20, &enabled, sizeof(enabled));  // DWMWA_USE_IMMERSIVE_DARK_MODE
    DwmSetWindowAttribute(hwnd, 19, &enabled, sizeof(enabled));  // 旧版本兼容

    // 2) Windows 11 22H2+ 自定义标题栏颜色 (DWMWA_CAPTION_COLOR = 35 / DWMWA_TEXT_COLOR = 36)
    //    COLORREF 为 0x00BBGGRR，与 Miuix Canvas #0D0D0F / #F7F7F7 保持一致
    const COLORREF captionColor = dark ? 0x000F0D0D : 0x00F7F7F7;   // #0D0D0F / #F7F7F7
    const COLORREF textColor    = dark ? 0x00F5F2F2 : 0x001A1A1A;   // #F2F2F5 / #1A1A1A
    DwmSetWindowAttribute(hwnd, 35, &captionColor, sizeof(captionColor));
    DwmSetWindowAttribute(hwnd, 36, &textColor, sizeof(textColor));
#else
    Q_UNUSED(widget);
#endif
}

void ThemeManager::installDarkTitleBar(QWidget* widget)
{
#ifdef Q_OS_WIN
    if (!widget) return;
    // 立即应用一次 (窗口句柄可能已存在)
    applyDarkTitleBar(widget);

    auto* watcher = new TitleBarThemeWatcher(widget);
    widget->installEventFilter(watcher);

    // 主题切换时同步刷新所有已打开窗口的标题栏
    ThemeManager* mgr = &instance();
    mgr->connect(mgr, &ThemeManager::themeChanged, widget, [widget](bool) {
        applyDarkTitleBar(widget);
    });
#else
    Q_UNUSED(widget);
#endif
}

void ThemeManager::polishRoundedPopup(QWidget* popup)
{
    if (!popup) return;
    // 无条件移除 Qt 6.8 QWindows11Style::polish 挂载的软件投影效果（会被裁剪出黑/灰三角边角）
    if (popup->graphicsEffect()) {
        popup->setGraphicsEffect(nullptr);
    }
    static const char* kFlag = "scrshot_rounded_popup_polished";
    if (!popup->property(kFlag).toBool()) {
        popup->setProperty(kFlag, true);
        const Qt::WindowFlags desired =
            popup->windowFlags() | Qt::FramelessWindowHint | Qt::NoDropShadowWindowHint;
        if (popup->windowFlags() != desired) {
            if (!popup->isVisible()) {
                popup->setWindowFlags(desired);
            } else if (!popup->testAttribute(Qt::WA_WState_Created)) {
                popup->overrideWindowFlags(desired);
            }
        }
        popup->setAttribute(Qt::WA_TranslucentBackground, true);
        popup->setAttribute(Qt::WA_OpaquePaintEvent, false);
        popup->setAutoFillBackground(false);
    }
#ifdef Q_OS_WIN
    disableDwmWindowRounding(popup);
#endif
}

void ThemeManager::polishComboBoxPopup(QComboBox* combo)
{
    if (!combo) return;
    QAbstractItemView* view = combo->view();
    if (!view) return;

    if (view->graphicsEffect()) {
        view->setGraphicsEffect(nullptr);
    }
    if (QWidget* vp = view->viewport()) {
        vp->setAutoFillBackground(false);
        QPalette vpPal = vp->palette();
        vpPal.setColor(QPalette::Base, Qt::transparent);
        vpPal.setColor(QPalette::Window, Qt::transparent);
        vp->setPalette(vpPal);
    }

    if (QWidget* popup = view->parentWidget()) {
        if (popup != combo) {
            popup->setObjectName(QStringLiteral("scrshotComboPopup"));
            if (auto* frame = qobject_cast<QFrame*>(popup)) {
                frame->setFrameShape(QFrame::NoFrame);
                frame->setLineWidth(0);
            }
            QPalette pPal = popup->palette();
            pPal.setColor(QPalette::Window, Qt::transparent);
            pPal.setColor(QPalette::Base, Qt::transparent);
            popup->setPalette(pPal);
            polishRoundedPopup(popup);
        }
    }
}

void ThemeManager::installGlobalRoundedPopupFix(QObject* app)
{
    if (!app) return;
    static const char* kFlag = "scrshot_global_rounded_popup_installed";
    if (app->property(kFlag).toBool()) return;
    app->setProperty(kFlag, true);
    app->installEventFilter(new GlobalRoundedPopupFilter(app));
}
