const test = require('node:test');
const assert = require('node:assert/strict');

const { shouldStartFresh, shouldBlockArchivedSession } = require('../src/session-launch');
test('an uncached ordinary session still starts fresh', () => {
  assert.equal(shouldStartFresh({
    isNew: false,
    isPlainTerminal: false,
    hasCachedSession: false,
  }), true);
});

test('new-session requests always start fresh', () => {
  assert.equal(shouldStartFresh({
    isNew: true,
    isPlainTerminal: false,
    hasCachedSession: true,
  }), true);
});

test('a cached existing session resumes normally', () => {
  assert.equal(shouldStartFresh({
    isNew: false,
    isPlainTerminal: false,
    hasCachedSession: true,
  }), false);
});

test('an archived existing session is blocked until it is unarchived', () => {
  assert.equal(shouldBlockArchivedSession({
    isNew: false,
    isPlainTerminal: false,
    archived: 1,
  }), true);
  assert.equal(shouldBlockArchivedSession({
    isNew: false,
    isPlainTerminal: false,
    archived: 0,
  }), false);
});

test('archive metadata does not block new or plain terminal launches', () => {
  assert.equal(shouldBlockArchivedSession({
    isNew: true,
    isPlainTerminal: false,
    archived: 1,
  }), false);
  assert.equal(shouldBlockArchivedSession({
    isNew: false,
    isPlainTerminal: true,
    archived: 1,
  }), false);
});
