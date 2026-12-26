#pragma once
#include <QString>

class StartupManager
{
public:
    static StartupManager& instance();

    bool isAutoStartEnabled() const;
    bool setAutoStartEnabled(bool enable, QString* errorMsg = nullptr);

    bool isSilentStartEnabled() const;
    void setSilentStartEnabled(bool enable);

    void syncAutoStartCommandIfEnabled();

private:
    StartupManager() = default;
    ~StartupManager() = default;
    StartupManager(const StartupManager&) = delete;
    StartupManager& operator=(const StartupManager&) = delete;

    QString buildAutoStartCommand() const;
};
