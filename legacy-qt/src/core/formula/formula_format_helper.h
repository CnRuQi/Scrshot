#pragma once

#include <QString>
#include <QStringList>
#include <QRegularExpression>
#include <QMap>

class FormulaFormatHelper
{
public:
    // 将 LaTeX 包装为块级 Markdown ($$ ... $$)
    static QString toBlockMarkdown(const QString& latex)
    {
        QString trimmed = latex.trimmed();
        if (trimmed.isEmpty()) return QString();
        return QString("$$\n%1\n$$").arg(trimmed);
    }

    // 将 LaTeX 包装为行内 Markdown ($ ... $)
    static QString toInlineMarkdown(const QString& latex)
    {
        QString trimmed = latex.trimmed();
        if (trimmed.isEmpty()) return QString();
        return QString("$%1$").arg(trimmed);
    }

    // 将 LaTeX 转换为适用于 Microsoft Word 直接粘贴为原生公式对象的 MathML XML
    static QString toWordMathML(const QString& latex)
    {
        QString trimmed = latex.trimmed();
        if (trimmed.isEmpty()) return QString();

        // 如果传入的内容本身已经是标准 MathML 标签
        if (trimmed.startsWith("<math", Qt::CaseInsensitive)) {
            return trimmed;
        }

        // 解析并转换为 MathML 结构
        QString mathmlBody = convertLatexToMathMLBody(trimmed);

        // 构造 Word 原生识别的标准 MathML XML 包裹头
        return QString(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n"
            "<math xmlns=\"http://www.w3.org/1998/Math/MathML\" display=\"block\">\n"
            "  <mrow>\n"
            "    %1\n"
            "  </mrow>\n"
            "</math>"
        ).arg(mathmlBody);
    }

private:
    static QString escapeXml(const QString& text)
    {
        QString out;
        out.reserve(text.size());
        for (const QChar& ch : text) {
            if (ch == '&') {
                out += "&amp;";
            } else if (ch == '<') {
                out += "&lt;";
            } else if (ch == '>') {
                out += "&gt;";
            } else {
                out += ch;
            }
        }
        return out;
    }

    static QString wrapPlainTextSegment(const QString& text)
    {
        if (text.isEmpty()) {
            return QString();
        }
        static const QRegularExpression partRegex(R"((\d+)|([a-zA-Z]+)|([+\-=<>&()\[\]]))");
        QString out;
        out.reserve(text.size() * 2);
        qsizetype lastPos = 0;
        QRegularExpressionMatchIterator it = partRegex.globalMatch(text);
        while (it.hasNext()) {
            QRegularExpressionMatch m = it.next();
            if (m.capturedStart() > lastPos) {
                out += escapeXml(text.mid(lastPos, m.capturedStart() - lastPos));
            }
            if (!m.captured(1).isEmpty()) {
                out += QString("<mn>%1</mn>").arg(m.captured(1));
            } else if (!m.captured(2).isEmpty()) {
                out += QString("<mi>%1</mi>").arg(m.captured(2));
            } else {
                out += QString("<mo>%1</mo>").arg(escapeXml(m.captured(3)));
            }
            lastPos = m.capturedEnd();
        }
        if (lastPos < text.size()) {
            out += escapeXml(text.mid(lastPos));
        }
        return out;
    }

    static QString convertLatexToMathMLBody(const QString& latex)
    {
        QString s = latex;

        // 1. 先处理 \text{...} 并对其文本内容做 XML 转义
        static const QRegularExpression textRegex(R"(\\text\{([^}]+)\})");
        {
            QString out;
            out.reserve(s.size());
            qsizetype lastPos = 0;
            QRegularExpressionMatchIterator it = textRegex.globalMatch(s);
            while (it.hasNext()) {
                QRegularExpressionMatch m = it.next();
                out += s.mid(lastPos, m.capturedStart() - lastPos);
                out += QString("<mtext>%1</mtext>").arg(escapeXml(m.captured(1)));
                lastPos = m.capturedEnd();
            }
            out += s.mid(lastPos);
            s = out;
        }

        // 2. 希腊字母与常用数学算子表
        static const QMap<QString, QString> symbolMap = {
            {"\\alpha", "&#x03B1;"}, {"\\beta", "&#x03B2;"}, {"\\gamma", "&#x03B3;"},
            {"\\delta", "&#x03B4;"}, {"\\epsilon", "&#x03B5;"}, {"\\zeta", "&#x03B6;"},
            {"\\eta", "&#x03B7;"}, {"\\theta", "&#x03B8;"}, {"\\iota", "&#x03B9;"},
            {"\\kappa", "&#x03BA;"}, {"\\lambda", "&#x03BB;"}, {"\\mu", "&#x03BC;"},
            {"\\nu", "&#x03BD;"}, {"\\xi", "&#x03BE;"}, {"\\pi", "&#x03C0;"},
            {"\\rho", "&#x03C1;"}, {"\\sigma", "&#x03C3;"}, {"\\tau", "&#x03C4;"},
            {"\\upsilon", "&#x03C5;"}, {"\\phi", "&#x03C6;"}, {"\\chi", "&#x03C7;"},
            {"\\psi", "&#x03C8;"}, {"\\omega", "&#x03C9;"},
            {"\\Gamma", "&#x0393;"}, {"\\Delta", "&#x0394;"}, {"\\Theta", "&#x0398;"},
            {"\\Lambda", "&#x039B;"}, {"\\Xi", "&#x039E;"}, {"\\Pi", "&#x03A0;"},
            {"\\Sigma", "&#x03A3;"}, {"\\Upsilon", "&#x03A5;"}, {"\\Phi", "&#x03A6;"},
            {"\\Psi", "&#x03A8;"}, {"\\Omega", "&#x03A9;"},
            {"\\infty", "&#x221E;"}, {"\\pm", "&#x00B1;"}, {"\\times", "&#x00D7;"},
            {"\\div", "&#x00F7;"}, {"\\cdot", "&#x22C5;"}, {"\\neq", "&#x2260;"},
            {"\\leq", "&#x2264;"}, {"\\geq", "&#x2265;"}, {"\\approx", "&#x2248;"},
            {"\\forall", "&#x2200;"}, {"\\exists", "&#x2203;"}, {"\\in", "&#x2208;"},
            {"\\notin", "&#x2209;"}, {"\\subset", "&#x2282;"}, {"\\subseteq", "&#x2286;"},
            {"\\cup", "&#x222A;"}, {"\\cap", "&#x2229;"}, {"\\to", "&#x2192;"},
            {"\\leftarrow", "&#x2190;"}, {"\\rightarrow", "&#x2192;"},
            {"\\Leftarrow", "&#x21D0;"}, {"\\Rightarrow", "&#x21D2;"},
            {"\\sum", "&#x2211;"}, {"\\prod", "&#x220F;"}, {"\\int", "&#x222B;"},
            {"\\oint", "&#x222E;"}, {"\\partial", "&#x2202;"}, {"\\nabla", "&#x2207;"}
        };

        // 按完整 LaTeX 命令词元匹配，防止 \in 破坏 \int / \infty，且跳过已生成的 <mtext>...</mtext>
        static const QRegularExpression cmdOrMtextRegex(
            R"((<mtext>.*?</mtext>)|(\\[a-zA-Z]+))",
            QRegularExpression::DotMatchesEverythingOption
        );
        {
            QString out;
            out.reserve(s.size());
            qsizetype lastPos = 0;
            QRegularExpressionMatchIterator it = cmdOrMtextRegex.globalMatch(s);
            while (it.hasNext()) {
                QRegularExpressionMatch m = it.next();
                if (!m.captured(1).isEmpty()) {
                    continue;
                }
                QString cmd = m.captured(2);
                auto symIt = symbolMap.constFind(cmd);
                if (symIt != symbolMap.constEnd()) {
                    out += s.mid(lastPos, m.capturedStart() - lastPos);
                    out += QString("<mo>%1</mo>").arg(symIt.value());
                    lastPos = m.capturedEnd();
                }
            }
            out += s.mid(lastPos);
            s = out;
        }

        // 3. 替换常见间距命令（按词元边界匹配，跳过 <mtext>）
        static const QRegularExpression spaceCmdRegex(
            R"((<mtext>.*?</mtext>)|(\\(?:quad|qquad)(?![a-zA-Z])|\\[,;!]))",
            QRegularExpression::DotMatchesEverythingOption
        );
        {
            QString out;
            out.reserve(s.size());
            qsizetype lastPos = 0;
            QRegularExpressionMatchIterator it = spaceCmdRegex.globalMatch(s);
            while (it.hasNext()) {
                QRegularExpressionMatch m = it.next();
                if (!m.captured(1).isEmpty()) {
                    continue;
                }
                out += s.mid(lastPos, m.capturedStart() - lastPos);
                out += ' ';
                lastPos = m.capturedEnd();
            }
            out += s.mid(lastPos);
            s = out;
        }

        // 4. 分数与根号转换（循环处理任意嵌套）
        static const QRegularExpression fracRegex(R"(\\frac\{([^{}]+)\}\{([^{}]+)\})");
        static const QRegularExpression rootNRegex(R"(\\sqrt\[([^{}\]]+)\]\{([^{}]+)\})");
        static const QRegularExpression sqrtRegex(R"(\\sqrt\{([^{}]+)\})");
        bool changed = true;
        while (changed) {
            QString prev = s;
            s.replace(fracRegex, "<mfrac><mrow>\\1</mrow><mrow>\\2</mrow></mfrac>");
            s.replace(rootNRegex, "<mroot><mrow>\\2</mrow><mrow>\\1</mrow></mroot>");
            s.replace(sqrtRegex, "<msqrt><mrow>\\1</mrow></msqrt>");
            changed = (s != prev);
        }

        // 5. 上下标转换（循环处理嵌套上下标）
        static const QRegularExpression subSupRegex(R"(([a-zA-Z0-9]+|<m[a-z]+>[^<]+</m[a-z]+>)_\{([^{}]+)\}\^\{([^{}]+)\})");
        static const QRegularExpression supSubRegex(R"(([a-zA-Z0-9]+|<m[a-z]+>[^<]+</m[a-z]+>)\^\{([^{}]+)\}_\{([^{}]+)\})");
        static const QRegularExpression subRegex(R"(([a-zA-Z0-9]+|<m[a-z]+>[^<]+</m[a-z]+>)_\{([^{}]+)\})");
        static const QRegularExpression supRegex(R"(([a-zA-Z0-9]+|<m[a-z]+>[^<]+</m[a-z]+>)\^\{([^{}]+)\})");
        changed = true;
        while (changed) {
            QString prev = s;
            s.replace(subSupRegex, "<msubsup><mrow>\\1</mrow><mrow>\\2</mrow><mrow>\\3</mrow></msubsup>");
            s.replace(supSubRegex, "<msubsup><mrow>\\1</mrow><mrow>\\3</mrow><mrow>\\2</mrow></msubsup>");
            s.replace(subRegex, "<msub><mrow>\\1</mrow><mrow>\\2</mrow></msub>");
            s.replace(supRegex, "<msup><mrow>\\1</mrow><mrow>\\2</mrow></msup>");
            changed = (s != prev);
        }

        // 6. 仅对已生成 MathML 标签之外的纯文本段执行 XML 转义与 <mn>/<mi>/<mo> 包裹
        static const QRegularExpression xmlTokenRegex(
            R"((<mtext>.*?</mtext>|<mo>&#x[0-9A-Fa-f]+;</mo>|</?(?:mfrac|msqrt|mroot|msubsup|msub|msup|mrow|mtext|mo|mi|mn)>))",
            QRegularExpression::DotMatchesEverythingOption
        );
        QString finalOut;
        finalOut.reserve(s.size() * 2);
        qsizetype lastPos = 0;
        QRegularExpressionMatchIterator it = xmlTokenRegex.globalMatch(s);
        while (it.hasNext()) {
            QRegularExpressionMatch m = it.next();
            if (m.capturedStart() > lastPos) {
                finalOut += wrapPlainTextSegment(s.mid(lastPos, m.capturedStart() - lastPos));
            }
            finalOut += m.captured(1);
            lastPos = m.capturedEnd();
        }
        if (lastPos < s.size()) {
            finalOut += wrapPlainTextSegment(s.mid(lastPos));
        }
        return finalOut;
    }
};
