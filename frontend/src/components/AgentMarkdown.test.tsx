import assert from 'node:assert/strict';
import React from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import {
  AgentMarkdown,
  cjkFriendlyEmphasis,
  extractAgentMarkdownParts,
  handleAgentMarkdownLinkClick,
  transformAgentMarkdownUrl,
} from './AgentMarkdown';
import { htmlLangForLocale } from '../context/workspace/workspaceContextUtils';
import { handleMarkdownLinkClick } from '../utils/markdownFileLinks';
import { fileHrefToPath, isPathWithinWorkspace } from '../utils/readOnlyLinks';

// Only the first non-empty line addresses anyone.
const parts = extractAgentMarkdownParts('\n@you @codex 結論在前\n\n@claude 這行是內文，不是收件人');
assert.deepEqual(parts.mentions, ['@you', '@codex']);
assert.match(parts.markdown, /^結論在前/);
assert.match(parts.markdown, /@claude 這行是內文/);

// Body text sits above secondary text; inline code is light and wraps with
// rounded ends on each line.
const markup = renderToStaticMarkup(<AgentMarkdown content={'用 `brain.rs` 修好了'} />);
assert.match(markup, /text-\[var\(--ink-body,var\(--ink\)\)\]/);
assert.doesNotMatch(markup, /text-\[var\(--ink-muted\)\][^"]*select-text/);
assert.match(markup, /\[text-autospace:normal\]/);
// Adjacent full-width punctuation: the first mark is set half-width, so the
// pair does not show a whole empty cell; lone marks and code are untouched.
const punctuation = renderToStaticMarkup(
  <AgentMarkdown content={'結論（效果最明顯）：可以。用 `a）：b` 試，好」。'} />,
);
assert.match(punctuation, /明顯<span class="cjk-halt cjk-halt-close">）<\/span>：可以。/);
assert.match(punctuation, /<code[^>]*>a）：b<\/code>/, 'code keeps its text');
assert.match(punctuation, /試，好<span class="cjk-halt cjk-halt-close">」<\/span>。/);
assert.doesNotMatch(punctuation, /text-spacing-trim/);
// An opening mark first in a pair is marked half-width but not as closing.
assert.match(
  renderToStaticMarkup(<AgentMarkdown content={'見（「甲」）'} />),
  /見<span class="cjk-halt cjk-halt-open">（<\/span>「甲<span class="cjk-halt cjk-halt-close">」<\/span>）/,
);

// A pair split by markup still closes up: the mark before the boundary is
// the one set half-width. Separate paragraphs and code never pair.
const across = renderToStaticMarkup(
  <AgentMarkdown
    content={'**第一階段（效果）**：開始。\n\n他說「**好**」，然後。\n\n結尾。\n\n「下一段\n\n看 `x`：y（`z`）。'}
  />,
);
assert.match(across, /效果<span class="cjk-halt cjk-halt-close">）<\/span><\/strong>：開始/);
assert.match(across, /<strong>好<\/strong><span class="cjk-halt cjk-halt-close">」<\/span>，然後/);
assert.match(across, /結尾。<\/p>/, 'no pair across paragraphs');
assert.match(across, /<\/code>：y（<code/, 'code breaks a pair');
assert.match(
  across,
  /<\/code><span class="cjk-halt cjk-halt-close">）<\/span>。<\/p>/,
  'a pair after code still closes up within its text',
);
const code = markup.match(/<code class="([^"]*)"/)?.[1] ?? '';
assert.doesNotMatch(code, /\bborder\b/);
assert.match(code, /font-normal/);
assert.match(code, /\[box-decoration-break:clone\]/);

// Chinese names its script, so CSS can pick Traditional or Simplified glyphs.
assert.equal(htmlLangForLocale('zh-TW' as Parameters<typeof htmlLangForLocale>[0]), 'zh-Hant');
assert.equal(htmlLangForLocale('zh'), 'zh-Hans');
assert.equal(htmlLangForLocale('ja'), 'ja');
assert.equal(htmlLangForLocale('en'), 'en');

// ---- Bold next to Chinese punctuation ----------------------------------------
const bold = (md: string) => renderToStaticMarkup(<AgentMarkdown content={md} />);
// A closing ** after punctuation and before a letter still closes.
assert.match(bold('**他說「好」。**接著是一般文字。'), /<strong>他說「好<span class="cjk-halt cjk-halt-close">」<\/span>。<\/strong>接著/);
// An opening ** after a letter and before punctuation still opens.
assert.match(bold('文字**「引號」**後面'), /文字<strong>「引號」<\/strong>後面/);
// No zero-width space is added to the page.
assert.ok(!bold('**他說「好」。**接著').includes('​'));
// Runs of bold separated by punctuation still pair up as written.
assert.match(bold('**重點**、**次重點**、**再一個**。'), /<strong>重點<\/strong>、<strong>次重點<\/strong>、<strong>再一個<\/strong>。/);
// Code is left alone.
assert.equal(cjkFriendlyEmphasis('`。**接`'), '`。**接`');
assert.equal(cjkFriendlyEmphasis('```\n。**接\n```'), '```\n。**接\n```');
// Plain English emphasis is untouched.
assert.equal(cjkFriendlyEmphasis('a **b** c'), 'a **b** c');
// The private-use mark used for this never reaches the page.
assert.ok(!bold('**他說「好」。**接著').includes(''));
// Every fence family and length is code: tildes, longer fences, unclosed fences.
assert.equal(cjkFriendlyEmphasis('~~~python\nname = "。**接"\n~~~'), '~~~python\nname = "。**接"\n~~~');
assert.equal(cjkFriendlyEmphasis('````\n```\n。**接\n````'), '````\n```\n。**接\n````');
assert.equal(cjkFriendlyEmphasis('~~~\n。**接\n```\n。**接'), '~~~\n。**接\n```\n。**接');
assert.equal(cjkFriendlyEmphasis('``a ` 。**接``'), '``a ` 。**接``');
// Copied code keeps its exact text even when prose around it is adjusted.
assert.match(
  bold('**他說「好」。**接著\n\n~~~\nname = "。**接"\n~~~'),
  /name = &quot;。\*\*接&quot;/,
);
// Link destinations, reference definitions and URLs keep every character.
assert.equal(cjkFriendlyEmphasis('[開啟](https://example.com/。**接)'), '[開啟](https://example.com/。**接)');
assert.equal(cjkFriendlyEmphasis('[a]: https://example.com/。**接'), '[a]: https://example.com/。**接');
assert.equal(cjkFriendlyEmphasis('見 https://example.com/。**接'), '見 https://example.com/。**接');
assert.match(
  bold('**他說「好」。**接著 [開啟](https://example.com/。**接)'),
  /href="https:\/\/example.com\/%E3%80%82\*\*%E6%8E%A5"/,
);
// Zero-width spaces the author wrote are kept.
assert.match(bold('alpha​beta'), /alpha​beta/);
assert.match(bold('**他說「好」。**接著 alpha​beta'), /alpha​beta/);
assert.equal(
  cjkFriendlyEmphasis('- 步驟\n  ```\n  。**接\n  ```'),
  '- 步驟\n  ```\n  。**接\n  ```',
);

// An opening pair split by markup trims the first mark.
assert.match(
  bold('見（**「甲」**）與（「乙」）。'),
  /見<span class="cjk-halt cjk-halt-open cjk-halt-cross">（<\/span><strong>/,
);

// ---- Local file:// links -----------------------------------------------------
assert.equal(
  transformAgentMarkdownUrl('file:///Users/airm1_ade/demo.png'),
  'file:///Users/airm1_ade/demo.png',
);
assert.equal(
  transformAgentMarkdownUrl('file://localhost/Users/airm1_ade/demo.svg'),
  'file://localhost/Users/airm1_ade/demo.svg',
);
assert.equal(
  transformAgentMarkdownUrl('file:///C:/Users/demo/notes.md#L10-L20'),
  'file:///C:/Users/demo/notes.md#L10-L20',
);
assert.equal(transformAgentMarkdownUrl('file://'), '');
assert.equal(transformAgentMarkdownUrl('file:///repo%5Cnotes.txt'), '');
assert.equal(transformAgentMarkdownUrl('file:///repo%2Fnotes.txt'), '');
assert.equal(
  transformAgentMarkdownUrl('file:///Users/airm1_ade/OneDrive-%E5%80%8B%E4%BA%BA/a%20b%231%5Cc.txt'),
  '',
);
assert.equal(transformAgentMarkdownUrl('https://example.com/a'), 'https://example.com/a');
assert.equal(transformAgentMarkdownUrl('javascript:alert(1)'), '');
assert.equal(transformAgentMarkdownUrl('data:text/html,<script>alert(1)</script>'), '');

assert.equal(
  fileHrefToPath('file:///Users/airm1_ade/OneDrive-%E5%80%8B%E4%BA%BA/a%20b%231.md#L10-L20'),
  '/Users/airm1_ade/OneDrive-個人/a b#1.md',
);
assert.equal(
  fileHrefToPath('file://localhost/Users/airm1_ade/demo.svg'),
  '/Users/airm1_ade/demo.svg',
);
// Encoded path separators (%2F, %5C) and NUL (%00) are rejected even when mixed
// with valid percent-encoded spaces, hashes, or CJK characters.
assert.equal(fileHrefToPath('file:///repo%5Cnotes.txt'), null);
assert.equal(fileHrefToPath('file:///repo%2Fnotes.txt'), null);
assert.equal(
  fileHrefToPath('file:///Users/airm1_ade/OneDrive-%E5%80%8B%E4%BA%BA/a%20b%231%5Cc.txt'),
  null,
);
assert.equal(
  fileHrefToPath('file:///Users/airm1_ade/OneDrive-%E5%80%8B%E4%BA%BA/a%20b%231%2Fc.txt'),
  null,
);
assert.equal(fileHrefToPath('file:///Users/airm1_ade/bad%00.txt'), null);
assert.equal(fileHrefToPath('file:///C:/repo/file.ts'), 'C:\\repo\\file.ts');

assert.equal(isPathWithinWorkspace('/repo/src/a.ts', '/repo'), true);
assert.equal(isPathWithinWorkspace('/repo/src/a.ts', '/repo/'), true);
assert.equal(isPathWithinWorkspace('/repo', '/repo'), false);
assert.equal(isPathWithinWorkspace('/repo-other/a.ts', '/repo'), false);
assert.equal(isPathWithinWorkspace('/repo\\notes.txt', '/repo'), false);
assert.equal(isPathWithinWorkspace('/repo/../secret.txt', '/repo'), false);
assert.equal(isPathWithinWorkspace('C:\\Repo\\src\\a.ts', 'c:\\Repo\\'), true);

const fileLinkMarkup = renderToStaticMarkup(
  <AgentMarkdown content="[圖檔](file:///Users/airm1_ade/OneDrive-個人/wavedrom%20demo.png)" />,
);
assert.match(
  fileLinkMarkup,
  /href="file:\/\/\/Users\/airm1_ade\/OneDrive-%E5%80%8B%E4%BA%BA\/wavedrom%20demo\.png"/,
);
assert.match(
  fileLinkMarkup,
  /title="\/Users\/airm1_ade\/OneDrive-個人\/wavedrom demo\.png"/,
);
assert.doesNotMatch(fileLinkMarkup, /target="_blank"/);

const xssMarkup = renderToStaticMarkup(
  <AgentMarkdown content="[bad](javascript:alert(1))" />,
);
assert.match(xssMarkup, /href=""/);

let prevented = false;
let openedFilePath = '';
handleAgentMarkdownLinkClick(
  {
    preventDefault: () => {
      prevented = true;
    },
  },
  'file:///Users/airm1_ade/demo.png#L5',
  (path) => {
    openedFilePath = path;
  },
);
assert.equal(prevented, true);
assert.equal(openedFilePath, '/Users/airm1_ade/demo.png');

let fallbackPrevented = false;
handleAgentMarkdownLinkClick(
  {
    preventDefault: () => {
      fallbackPrevented = true;
    },
  },
  'file:///Users/airm1_ade/demo.png',
);
assert.equal(fallbackPrevented, true);

// ChatMarkdown path: prevents default navigation for file:// links even without onOpenFile.
let chatFallbackPrevented = false;
handleMarkdownLinkClick(
  {
    preventDefault: () => {
      chatFallbackPrevented = true;
    },
  },
  'file:///Users/airm1_ade/OneDrive-%E5%80%8B%E4%BA%BA/demo%20%231.png',
  { relativeBasePath: null },
);
assert.equal(chatFallbackPrevented, true);

let chatCallbackPrevented = false;
let chatCallbackPath = '';
handleMarkdownLinkClick(
  {
    preventDefault: () => {
      chatCallbackPrevented = true;
    },
  },
  'file:///Users/airm1_ade/OneDrive-%E5%80%8B%E4%BA%BA/demo%20%231.png',
  {
    relativeBasePath: '/Users/airm1_ade/repo',
    onOpenFile: (absPath) => {
      chatCallbackPath = absPath;
    },
  },
);
assert.equal(chatCallbackPrevented, true);
assert.equal(chatCallbackPath, '/Users/airm1_ade/OneDrive-個人/demo #1.png');

let relativePrevented = false;
let relativePath = '';
handleMarkdownLinkClick(
  {
    preventDefault: () => {
      relativePrevented = true;
    },
  },
  'src/app.ts',
  {
    relativeBasePath: '/Users/airm1_ade/repo',
    onOpenFile: (absPath) => {
      relativePath = absPath;
    },
  },
);
assert.equal(relativePrevented, true);
assert.equal(relativePath, '/Users/airm1_ade/repo/src/app.ts');

console.log('agent markdown tests passed');
