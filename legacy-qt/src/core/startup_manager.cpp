#include "startup_manager.h"
#include "app_settings.h"

#include <QCoreApplication>
#include <QDir>
#include <QSettings>

#ifdef Q_OS_WIN
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#include <windows.h>

#include <string>
#include <vector>

namespace {

constexpr wchar_t kRunKeyPath[] = L"Software\\Microsoft\\Windows\\CurrentVersion\\Run";
constexpr wchar_t kRunValueName[] = L"Scrshot";

LONG writeRunCommand(HKEY hKey, const QString& command)
{
    const std::wstring cmd = command.toStdWString();
    const DWORD byteLen = static_cast<DWORD>((cmd.size() + 1) * sizeof(wchar_t));
    return RegSetValueExW(
        hKey,
        kRunValueName,
        0,
        REG_SZ,
        reinterpret_cast<const BYTE*>(cmd.c_str()),
        byteLen);
}

} // namespace
#endif

StartupManager& StartupManager::instance()
{
    static StartupManager s_instance;
    return s_instance;
}

QString StartupManager::buildAutoStartCommand() const
{
    const QString exePath = QDir::toNativeSeparators(QCoreApplication::applicationFilePath());
    QString cmd = QStringLiteral("\"%1\"").arg(exePath);
    if (isSilentStartEnabled()) {
        cmd += QStringLiteral(" --silent");
    }
    return cmd;
}

bool StartupManager::isAutoStartEnabled() const
{
#ifdef Q_OS_WIN
    HKEY hKey = nullptr;
    const LONG openRes = RegOpenKeyExW(HKEY_CURRENT_USER, kRunKeyPath, 0, KEY_READ, &hKey);
    if (openRes != ERROR_SUCCESS) {
        return false;
    }

    DWORD type = 0;
    DWORD dataSize = 0;
    LONG queryRes = RegQueryValueExW(hKey, kRunValueName, nullptr, &type, nullptr, &dataSize);
    if (queryRes != ERROR_SUCCESS || (type != REG_SZ && type != REG_EXPAND_SZ) || dataSize == 0) {
        RegCloseKey(hKey);
        return false;
    }

    const size_t charCount = (static_cast<size_t>(dataSize) + sizeof(wchar_t) - 1) / sizeof(wchar_t);
    std::vector<wchar_t> buffer(charCount + 1, L'\0');
    DWORD readBytes = static_cast<DWORD>(charCount * sizeof(wchar_t));
    queryRes = RegQueryValueExW(
        hKey,
        kRunValueName,
        nullptr,
        &type,
        reinterpret_cast<LPBYTE>(buffer.data()),
        &readBytes);
    RegCloseKey(hKey);

    if (queryRes != ERROR_SUCCESS || (type != REG_SZ && type != REG_EXPAND_SZ) || readBytes == 0) {
        return false;
    }

    const size_t actualChars = static_cast<size_t>(readBytes) / sizeof(wchar_t);
    if (actualChars == 0) {
        return false;
    }
    // 防止注册表原值未以 '\0' 结尾时越界读取
    buffer[actualChars] = L'\0';
    return !QString::fromWCharArray(buffer.data()).trimmed().isEmpty();
#else
    return appSettings().value(QStringLiteral("Startup/AutoStart"), false).toBool();
#endif
}

bool StartupManager::setAutoStartEnabled(bool enable, QString* errorMsg)
{
#ifdef Q_OS_WIN
    HKEY hKey = nullptr;
    const LONG openRes = RegCreateKeyExW(
        HKEY_CURRENT_USER,
        kRunKeyPath,
        0,
        nullptr,
        REG_OPTION_NON_VOLATILE,
        KEY_SET_VALUE,
        nullptr,
        &hKey,
        nullptr);
    if (openRes != ERROR_SUCCESS) {
        if (errorMsg) {
            *errorMsg = QStringLiteral("无法打开开机自启注册表项（错误码：%1）").arg(openRes);
        }
        return false;
    }

    if (enable) {
        const LONG writeRes = writeRunCommand(hKey, buildAutoStartCommand());
        RegCloseKey(hKey);
        if (writeRes != ERROR_SUCCESS) {
            if (errorMsg) {
                *errorMsg = QStringLiteral("写入开机自启注册表项失败（错误码：%1）").arg(writeRes);
            }
            return false;
        }
    } else {
        const LONG delRes = RegDeleteValueW(hKey, kRunValueName);
        RegCloseKey(hKey);
        if (delRes != ERROR_SUCCESS && delRes != ERROR_FILE_NOT_FOUND) {
            if (errorMsg) {
                *errorMsg = QStringLiteral("删除开机自启注册表项失败（错误码：%1）").arg(delRes);
            }
            return false;
        }
    }
#else
    Q_UNUSED(errorMsg);
#endif

    appSettings().setValue(QStringLiteral("Startup/AutoStart"), enable);
    appSettings().sync();
    return true;
}

bool StartupManager::isSilentStartEnabled() const
{
    return appSettings().value(QStringLiteral("Startup/SilentStart"), false).toBool();
}

void StartupManager::setSilentStartEnabled(bool enable)
{
    appSettings().setValue(QStringLiteral("Startup/SilentStart"), enable);
    appSettings().sync();
    syncAutoStartCommandIfEnabled();
}

void StartupManager::syncAutoStartCommandIfEnabled()
{
#ifdef Q_OS_WIN
    if (!isAutoStartEnabled()) {
        return;
    }

    HKEY hKey = nullptr;
    const LONG openRes = RegOpenKeyExW(HKEY_CURRENT_USER, kRunKeyPath, 0, KEY_SET_VALUE, &hKey);
    if (openRes != ERROR_SUCCESS) {
        return;
    }

    writeRunCommand(hKey, buildAutoStartCommand());
    RegCloseKey(hKey);
#endif
}
