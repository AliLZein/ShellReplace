import test from 'node:test';
import assert from 'node:assert/strict';
import {
  extractTargetFromEvent,
  moderateEvent,
  buildSummaryMarkdown,
  applyEnvConfigOverrides,
} from '../../.github/moderation/github-moderator.mjs';
import { loadConfig } from '../../.github/moderation/analyzer.mjs';
import { SCREENSHOT_LIVE_SAMPLE, BENIGN_SAMPLES } from './fixtures.mjs';

function makeMockFetch(calls) {
  return async (url, init = {}) => {
    calls.push({
      url: String(url),
      method: init.method || 'GET',
      body: init.body ? JSON.parse(init.body) : null,
    });
    if (String(url).includes('/users/')) {
      return {
        ok: true,
        status: 200,
        text: async () => JSON.stringify({ login: 'bot', created_at: new Date().toISOString() }),
      };
    }
    if (String(url).includes('/graphql')) {
      return {
        ok: true,
        status: 200,
        json: async () => ({
          data: { minimizeComment: { minimizedComment: { isMinimized: true, minimizedReason: 'ABUSE' } } },
        }),
      };
    }
    return {
      ok: true,
      status: 204,
      text: async () => '',
    };
  };
}

test('minimizes malicious issue_comment via GraphQL in default hide mode', async () => {
  const calls = [];
  const payload = {
    action: 'created',
    repository: { full_name: 'acme/widget' },
    issue: { number: 42 },
    comment: {
      id: 9001,
      node_id: 'IC_kwDO12345',
      html_url: 'https://github.com/acme/widget/issues/42#issuecomment-9001',
      body: SCREENSHOT_LIVE_SAMPLE,
      author_association: 'NONE',
      user: { login: 'fiendgrackleengage' },
    },
  };

  const result = await moderateEvent({
    eventName: 'issue_comment',
    payload,
    config: { ...loadConfig(), actionMode: 'hide' },
    token: 'fake-token',
    fetchImpl: makeMockFetch(calls),
  });

  assert.equal(result.verdict.action, 'hide');
  assert.deepEqual(result.executedActions, ['minimize:ABUSE', 'post-warning-reply']);
  assert.equal(calls.length, 2);
  assert.match(calls[0].url, /\/graphql$/);
  assert.equal(calls[0].body.variables.subjectId, 'IC_kwDO12345');
  assert.equal(calls[0].body.variables.classifier, 'ABUSE');
  assert.match(result.summaryMarkdown, /wininit\[\.\]sbs/);
  assert.doesNotMatch(result.summaryMarkdown, /https:\/\/wininit\.sbs/);
});

test('deletes malicious edited issue_comment in delete / tiered mode', async () => {
  const calls = [];
  const payload = {
    action: 'edited',
    repository: { full_name: 'acme/widget' },
    issue: { number: 42 },
    comment: {
      id: 9002,
      node_id: 'IC_kwDO99999',
      html_url: 'https://github.com/acme/widget/issues/42#issuecomment-9002',
      body: SCREENSHOT_LIVE_SAMPLE,
      author_association: 'NONE',
      user: { login: 'edit-bypass-bot' },
    },
  };

  const result = await moderateEvent({
    eventName: 'issue_comment',
    payload,
    config: { ...loadConfig(), actionMode: 'tiered' },
    token: 'fake-token',
    fetchImpl: makeMockFetch(calls),
  });

  assert.equal(result.verdict.action, 'delete');
  assert.deepEqual(result.executedActions, ['delete-issue-comment', 'post-warning-reply']);
  assert.equal(calls[0].method, 'DELETE');
  assert.match(calls[0].url, /\/repos\/acme\/widget\/issues\/comments\/9002$/);
});

test('handles pull_request_review_comment, discussion_comment, and issues events', async () => {
  const prCalls = [];
  const prRes = await moderateEvent({
    eventName: 'pull_request_review_comment',
    payload: {
      repository: { full_name: 'acme/widget' },
      pull_request: { number: 7 },
      comment: {
        id: 555,
        node_id: 'PRRC_555',
        body: SCREENSHOT_LIVE_SAMPLE,
        author_association: 'NONE',
        user: { login: 'bot1' },
      },
    },
    config: { ...loadConfig(), actionMode: 'delete' },
    token: 'fake-token',
    fetchImpl: makeMockFetch(prCalls),
  });
  assert.deepEqual(prRes.executedActions, ['delete-pr-review-comment']);
  assert.match(prCalls[0].url, /\/pulls\/comments\/555$/);

  const discCalls = [];
  const discRes = await moderateEvent({
    eventName: 'discussion_comment',
    payload: {
      repository: { full_name: 'acme/widget' },
      discussion: { number: 3 },
      comment: {
        id: 777,
        node_id: 'DC_777',
        body: SCREENSHOT_LIVE_SAMPLE,
        author_association: 'NONE',
        user: { login: 'bot2' },
      },
    },
    config: { ...loadConfig(), actionMode: 'delete' },
    token: 'fake-token',
    fetchImpl: makeMockFetch(discCalls),
  });
  assert.deepEqual(discRes.executedActions, ['delete-discussion-comment']);
  assert.match(discCalls[0].body.query, /deleteDiscussionComment/);

  const issueCalls = [];
  const issueRes = await moderateEvent({
    eventName: 'issues',
    payload: {
      repository: { full_name: 'acme/widget' },
      issue: {
        id: 888,
        number: 19,
        node_id: 'I_888',
        title: 'Quick fix for GPU crash',
        body: SCREENSHOT_LIVE_SAMPLE,
        author_association: 'NONE',
        user: { login: 'bot3' },
      },
    },
    config: { ...loadConfig(), actionMode: 'hide' },
    token: 'fake-token',
    fetchImpl: makeMockFetch(issueCalls),
  });
  assert.deepEqual(issueRes.executedActions, [
    'label:spam-moderated',
    'close-issue:not_planned',
    'post-warning-reply',
  ]);
});

test('makes zero API calls for benign comments or dry-run mode', async () => {
  const calls = [];
  const benignPayload = {
    repository: { full_name: 'acme/widget' },
    issue: { number: 1 },
    comment: {
      id: 10,
      node_id: 'IC_10',
      body: BENIGN_SAMPLES[0].body,
      author_association: 'NONE',
      user: { login: 'human' },
    },
  };

  const benignRes = await moderateEvent({
    eventName: 'issue_comment',
    payload: benignPayload,
    config: loadConfig(),
    token: 'fake-token',
    fetchImpl: makeMockFetch(calls),
  });
  assert.equal(benignRes.verdict.action, 'allow');
  assert.equal(calls.length, 0);

  const dryRunRes = await moderateEvent({
    eventName: 'issue_comment',
    payload: {
      ...benignPayload,
      comment: { ...benignPayload.comment, body: SCREENSHOT_LIVE_SAMPLE },
    },
    config: { ...loadConfig(), actionMode: 'dry-run' },
    token: 'fake-token',
    fetchImpl: makeMockFetch(calls),
  });
  assert.equal(dryRunRes.verdict.action, 'dry-run-moderate');
  assert.equal(dryRunRes.executedActions.length, 0);
  assert.equal(calls.length, 0);
});

test('extractTargetFromEvent supports workflow_dispatch manual dry-run tests', () => {
  const target = extractTargetFromEvent('workflow_dispatch', {
    repository: { full_name: 'acme/widget' },
    sender: { login: 'maintainer' },
    inputs: { sample_text: SCREENSHOT_LIVE_SAMPLE },
  });
  assert.equal(target.kind, 'manual_test');
  assert.equal(target.body, SCREENSHOT_LIVE_SAMPLE);
  const md = buildSummaryMarkdown(target, { action: 'dry-run-moderate', score: 100, rawScore: 200, findings: [], defangedIndicators: [] }, []);
  assert.match(md, /Comment Moderation Report/);
});

test('applyEnvConfigOverrides appends custom allowlists, blocklists, and action settings', () => {
  const base = loadConfig();
  const merged = applyEnvConfigOverrides(base, {
    MODERATION_ACTION_MODE: 'tiered',
    MODERATION_EXTRA_ALLOWED_URLS: 'https://example.org/install.ps1\nhttps://example.org/install.sh',
    MODERATION_EXTRA_BLOCKED_DOMAINS: 'bad1.sbs, bad2.top',
    MODERATION_POST_WARNING_REPLY: 'true',
  });
  assert.equal(merged.actionMode, 'tiered');
  assert.equal(merged.postWarningReply, true);
  assert.ok(merged.allowedInstallerUrls.includes('https://example.org/install.ps1'));
  assert.ok(merged.allowedInstallerUrls.includes('https://example.org/install.sh'));
  assert.ok(merged.blockedDomains.includes('bad1.sbs'));
  assert.ok(merged.blockedDomains.includes('bad2.top'));
});
