function escHtml(s: string): string {
  return s
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;');
}

function safeUrl(u: string): string {
  const t = u.trim();
  return /^https?:\/\//i.test(t) ? escHtml(t) : '#';
}

function inlineMd(raw: string): string {
  let s = escHtml(raw);
  s = s.replace(/`([^`]+)`/g, '<code>$1</code>');
  s = s.replace(/\[([^\]]+)\]\(([^)\s]+)\)/g, (_m, label: string, url: string) => {
    return `<a href="${safeUrl(url)}" target="_blank" rel="noopener noreferrer">${label}</a>`;
  });
  s = s.replace(/\*\*([^*]+)\*\*/g, '<strong>$1</strong>');
  s = s.replace(/(^|[^*])\*([^*\n]+)\*/g, '$1<em>$2</em>');
  s = s.replace(/\[(\d+)\]/g, '<sup class="cite" title="$1">[$1]</sup>');
  return s;
}

function splitRow(line: string): string[] {
  return line
    .trim()
    .replace(/^\|/, '')
    .replace(/\|$/, '')
    .split('|')
    .map((c) => inlineMd(c.trim()));
}

/** Safe, dependency-free Markdown → HTML for AI answers. */
export function renderMarkdown(md: string): string {
  if (!md) return '';
  const lines = md.replace(/\r\n?/g, '\n').split('\n');
  let html = '';
  let i = 0;
  let inList = false;
  let listTag: 'ul' | 'ol' = 'ul';

  const closeList = () => {
    if (inList) {
      html += `</${listTag}>`;
      inList = false;
    }
  };

  while (i < lines.length) {
    const line = lines[i];

    if (/^```/.test(line.trim())) {
      closeList();
      const buf: string[] = [];
      i++;
      while (i < lines.length && !/^```/.test(lines[i].trim())) {
        buf.push(lines[i]);
        i++;
      }
      i++;
      html += `<pre><code>${escHtml(buf.join('\n'))}</code></pre>`;
      continue;
    }

    if (/^\s*\|.*\|\s*$/.test(line) && i + 1 < lines.length && /^\s*\|[\s:\-|]+\|\s*$/.test(lines[i + 1])) {
      closeList();
      const head = splitRow(line);
      i += 2;
      const rows: string[][] = [];
      while (i < lines.length && /^\s*\|.*\|\s*$/.test(lines[i])) {
        rows.push(splitRow(lines[i]));
        i++;
      }
      html += '<div class="md-tablewrap"><table><thead><tr>';
      html += head.map((c) => `<th>${c}</th>`).join('');
      html += '</tr></thead><tbody>';
      for (const r of rows) {
        html += `<tr>${r.map((c) => `<td>${c}</td>`).join('')}</tr>`;
      }
      html += '</tbody></table></div>';
      continue;
    }

    const h = /^(#{1,4})\s+(.*)$/.exec(line);
    if (h) {
      closeList();
      const lvl = h[1].length;
      html += `<h${lvl}>${inlineMd(h[2])}</h${lvl}>`;
      i++;
      continue;
    }

    if (/^\s*[-*+]\s+/.test(line)) {
      if (!inList || listTag !== 'ul') {
        closeList();
        html += '<ul>';
        inList = true;
        listTag = 'ul';
      }
      html += `<li>${inlineMd(line.replace(/^\s*[-*+]\s+/, ''))}</li>`;
      i++;
      continue;
    }

    if (/^\s*\d+[.)]\s+/.test(line)) {
      if (!inList || listTag !== 'ol') {
        closeList();
        html += '<ol>';
        inList = true;
        listTag = 'ol';
      }
      html += `<li>${inlineMd(line.replace(/^\s*\d+[.)]\s+/, ''))}</li>`;
      i++;
      continue;
    }

    if (/^\s*>\s?/.test(line)) {
      closeList();
      html += `<blockquote>${inlineMd(line.replace(/^\s*>\s?/, ''))}</blockquote>`;
      i++;
      continue;
    }

    if (/^\s*(---|\*\*\*)\s*$/.test(line)) {
      closeList();
      html += '<hr />';
      i++;
      continue;
    }

    if (!line.trim()) {
      closeList();
      i++;
      continue;
    }

    closeList();
    const para: string[] = [line];
    i++;
    while (
      i < lines.length &&
      lines[i].trim() &&
      !/^(#{1,4}\s|```|\s*\||\s*[-*+]\s|\s*\d+[.)]\s|\s*>\s?|---)/.test(lines[i])
    ) {
      para.push(lines[i]);
      i++;
    }
    html += `<p>${inlineMd(para.join(' '))}</p>`;
  }
  closeList();
  return html;
}

export function stripMarkdown(md: string, max = 140): string {
  const plain = md
    .replace(/```[\s\S]*?```/g, ' ')
    .replace(/\[([^\]]+)\]\([^)]+\)/g, '$1')
    .replace(/[#>*_`|\-]+/g, ' ')
    .replace(/\[(\d+)\]/g, '')
    .replace(/\s+/g, ' ')
    .trim();
  return plain.length > max ? plain.slice(0, max).trimEnd() + '…' : plain;
}
