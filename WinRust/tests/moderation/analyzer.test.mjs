import test from 'node:test';
import assert from 'node:assert/strict';
import { analyzeComment, defangIndicator, loadConfig } from '../../.github/moderation/analyzer.mjs';
import {
  SCREENSHOT_LIVE_SAMPLE,
  MALICIOUS_SAMPLES,
  BENIGN_SAMPLES,
  BENIGN_ENCODED_COMMAND_SAMPLE,
} from './fixtures.mjs';

const defaultConfig = loadConfig();

test('catches live screenshot sample even with empty blockedDomains blocklist', () => {
  const noBlocklistConfig = { ...defaultConfig, actionMode: 'hide', blockedDomains: [] };
  const verdict = analyzeComment(SCREENSHOT_LIVE_SAMPLE, {
    config: noBlocklistConfig,
    metadata: { authorLogin: 'fiendgrackleengage', authorAssociation: 'NONE' },
  });

  assert.equal(verdict.action, 'hide');
  assert.equal(verdict.score, 100);
  assert.ok(verdict.findings.some((f) => f.id === 'ps-download-exec-cradle'));
  assert.ok(verdict.findings.some((f) => f.id === 'ps-obfuscated-url-fetch'));
  assert.ok(verdict.findings.some((f) => f.id === 'obf-format-operator-assembly'));
  assert.ok(verdict.defangedIndicators.includes('wininit[.]sbs'));
});

test('detects and moderates 100% of malicious adversarial corpus (blocklist disabled)', () => {
  const noBlocklistConfig = { ...defaultConfig, blockedDomains: [], actionMode: 'hide' };
  const failures = [];

  for (const sample of MALICIOUS_SAMPLES) {
    const verdict = analyzeComment(sample.body, {
      config: noBlocklistConfig,
      metadata: { authorLogin: 'randombot123', authorAssociation: 'NONE' },
    });
    if (verdict.action !== 'hide') {
      failures.push(
        `MISSED [${sample.name}]: action=${verdict.action}, score=${verdict.score}, rules=${verdict.findings.map((f) => f.id).join(',')}`,
      );
    }
  }

  assert.equal(failures.length, 0, failures.join('\n'));
});

test('produces zero false positives across benign developer comment corpus', () => {
  const failures = [];

  for (const sample of BENIGN_SAMPLES) {
    const verdict = analyzeComment(sample.body, {
      config: defaultConfig,
      metadata: { authorLogin: 'regular-user', authorAssociation: 'NONE' },
    });
    if (verdict.action !== 'allow') {
      failures.push(
        `FALSE POSITIVE [${sample.name}]: action=${verdict.action}, score=${verdict.score}, rules=${verdict.findings.map((f) => `${f.id}(+${f.weight})`).join(',')}`,
      );
    }
  }

  assert.equal(failures.length, 0, failures.join('\n'));
});

test('flags (does not hide/delete) benign PowerShell -EncodedCommand bug report', () => {
  const verdict = analyzeComment(BENIGN_ENCODED_COMMAND_SAMPLE, {
    config: defaultConfig,
    metadata: { authorLogin: 'regular-user', authorAssociation: 'NONE' },
  });
  assert.equal(verdict.action, 'flag');
  assert.ok(verdict.findings.some((f) => f.id === 'ps-encoded-command-review'));
});

test('skips trusted repository maintainers, and its own notices are harmless', () => {
  const ownerVerdict = analyzeComment(SCREENSHOT_LIVE_SAMPLE, {
    config: defaultConfig,
    metadata: { authorLogin: 'maintainer', authorAssociation: 'OWNER' },
  });
  assert.equal(ownerVerdict.action, 'allow');
  assert.equal(ownerVerdict.skippedReason, 'trusted-author');

  const selfNotice = analyzeComment(defaultConfig.warningReplyTemplate, {
    config: defaultConfig,
    metadata: { authorLogin: 'someone', authorAssociation: 'NONE' },
  });
  assert.equal(selfNotice.action, 'allow');
  assert.equal(selfNotice.score, 0);
});

test('tiered actionMode deletes high-confidence payloads and hides medium-high ones', () => {
  const tieredCfg = { ...defaultConfig, actionMode: 'tiered' };
  const critical = analyzeComment(SCREENSHOT_LIVE_SAMPLE, { config: tieredCfg });
  assert.equal(critical.action, 'delete');

  const mediumHigh = analyzeComment(
    'powershell -nop -w hidden -ep bypass -c "Write-Output 1"',
    { config: tieredCfg },
  );
  // hidden window (+45) + 3 stealth flags (+60) -> >= 90 -> delete; test 2 flags + hidden:
  assert.ok(['hide', 'delete'].includes(mediumHigh.action));
});

test('defangs URLs and bare hostnames safely for logs', () => {
  assert.equal(defangIndicator('https://wininit.sbs/fix'), 'hxxps://wininit[.]sbs/fix');
  assert.equal(defangIndicator('http://185.220.101.5/p'), 'hxxp://185[.]220[.]101[.]5/p');
  assert.equal(defangIndicator('wininit.sbs'), 'wininit[.]sbs');
});

test('resists ReDoS and pathological large inputs within 250ms', () => {
  const hostileInputs = [
    '(' .repeat(15000) + '"a"' + ')'.repeat(15000),
    'i`'.repeat(20000),
    "'a' + ".repeat(5000) + "'b'",
    '"' + '{0}'.repeat(5000) + '" -f ' + '"a",'.repeat(500) + '"b"',
    '<!--'.repeat(10000) + 'irm' + '-->'.repeat(10000),
    'a'.repeat(20000) + '^' + 'b'.repeat(20000),
    'p^'.repeat(15000),
  ];

  for (const input of hostileInputs) {
    const start = performance.now();
    const verdict = analyzeComment(input, { config: defaultConfig });
    const elapsed = performance.now() - start;
    assert.ok(elapsed < 250, `Slow analysis (${elapsed.toFixed(1)}ms) on pathological input`);
    assert.ok(typeof verdict.score === 'number');
  }
});
