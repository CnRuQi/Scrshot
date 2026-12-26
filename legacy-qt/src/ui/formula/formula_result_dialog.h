#pragma once

#include <QDialog>
#include <QPlainTextEdit>
#include <QPushButton>
#include <QLabel>
#include <QComboBox>
#include <QScrollArea>
#include <QSplitter>
#include <QHBoxLayout>
#include <QVBoxLayout>
#include <QPixmap>
#include "../../core/formula/formula_ocr_manager.h"

class FormulaResultDialog : public QDialog
{
    Q_OBJECT
public:
    explicit FormulaResultDialog(QWidget* parent = nullptr);
    ~FormulaResultDialog() override = default;

    // 设置选区原图并异步发起公式识别
    void startRecognition(const QPixmap& pixmap, qreal dpr = 1.0);

private:
    void setupUi();
    void applyTheme();
    void refreshIcons();
    void refreshEngineComboState();
    void onTokenConfigClicked();
    void renderOnlinePreview(const QString& latex);

    QPixmap m_sourceImage;
    qreal m_dpr = 1.0;
    FormulaOcrResult m_lastResult;

    // UI 组件
    QLabel* m_titleIconBadge = nullptr;
    QLabel* m_titleLabel = nullptr;
    QLabel* m_badgeLabel = nullptr;
    QLabel* m_modeLabel = nullptr;
    QLabel* m_origTitle = nullptr;
    QLabel* m_previewTitle = nullptr;
    QLabel* m_codeTitle = nullptr;

    QLabel* m_originalImgLabel = nullptr;
    QScrollArea* m_originalScrollArea = nullptr;

    QLabel* m_renderedFormulaLabel = nullptr;
    QScrollArea* m_renderedScrollArea = nullptr;
    QPushButton* m_onlineRenderBtn = nullptr;

    QComboBox* m_engineCombo = nullptr;
    quint64 m_requestSeq = 0;
    QPushButton* m_tokenBtn = nullptr;
    QPlainTextEdit* m_latexEdit = nullptr;
    QLabel* m_statusLabel = nullptr;

    QPushButton* m_copyLatexBtn = nullptr;
    QPushButton* m_copyMarkdownBtn = nullptr;
    QPushButton* m_copyWordBtn = nullptr;
    QPushButton* m_closeBtn = nullptr;

    bool m_copyLatexTemp = false;
    bool m_copyMarkdownTemp = false;
    bool m_copyWordTemp = false;
};
