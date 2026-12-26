#pragma once

#include <QString>

class QSettings;

/**
 * @brief 便携式（真绿色）数据目录
 *
 * Scrshot 采用完全便携的数据存储策略，**不写注册表、不留系统残留**：
 *
 * | 数据 | 位置 |
 * | :--- | :--- |
 * | 配置 | `<程序目录>/config/scrshot.ini` |
 * | 日志 | `<程序目录>/logs/scrshot.log` |
 *
 * 若程序目录不可写（例如被放在 `C:\Program Files`），自动回退到
 * `%APPDATA%/Scrshot/Scrshot/`，保证功能可用而不是静默失败。
 */
QString portableDataRoot();

// 配置文件完整路径 `<数据根目录>/config/scrshot.ini`（目录会自动创建）
QString portableConfigPath();

// 日志文件完整路径 `<数据根目录>/logs/scrshot.log`（目录会自动创建）
QString portableLogPath();

/**
 * @brief 全局配置对象（单例，IniFormat）
 *
 * 直接读写程序目录下的 `config/scrshot.ini`，不写注册表。
 */
QSettings& appSettings();
