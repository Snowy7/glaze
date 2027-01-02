import { test } from 'node:test';
import assert from 'node:assert/strict';
import { dueText, readOptions, readSchema, Tasks, type Model } from '../src/core.ts';
import { decode, encode } from '../src/text.ts';

const LIST = '0123456789abcdef0123456789abcdef';
const schema = { properties: {
  'Name': { id: 'title', type: 'title' }, 'Entered': { id: 'in', type: 'date' }, 'Due': { id: 'due', type: 'date' },
  'Type': { id: 'kind', type: 'select' },
  'Status': { id: 'st', type: 'status', status: { options: [{ id: 'a', name: 'To do' }, { id: 'b', name: 'Doing' }, { id: 'c', name: 'Done' }], groups: [{ name: 'To-do', option_ids: ['a'] }, { name: 'In progress', option_ids: ['b'] }, { name: 'Complete', option_ids: ['c'] }] } },
} };
const page = (id: string, status = 'To do', due?: string) => ({ id, url: `https://www.notion.so/${id}`, properties: {
  'Name': { id: 'title', type: 'title', title: [{ plain_text: `Task ${id}` }] }, 'Status': { id: 'st', type: 'status', status: { name: status } },
  'Due': { id: 'due', type: 'date', date: due ? { start: due } : null }, 'Type': { id: 'kind', type: 'select', select: { name: 'Errand' } } } });
const SETTINGS = JSON.stringify({ list: LIST, due: 'Due', kind: 'Type', 'hide-kind': 'Private', 'utc-offset': 3 });

function rig(token: string | undefined = 't') {
  const sent: any[] = []; const timers: string[] = []; const opened: string[] = []; let model!: Model;
  const t = new Tasks({
    token: () => token, saveToken: v => { token = v; }, send(method, path, body) { sent.push({ method, path, body }); return String(sent.length); },
    open: u => { opened.push(u); }, draw: (_i, m) => { model = m; }, after: id => { timers.push(id); }, now: () => Date.parse('2027-01-02T09:00:00Z'),
  });
  const ok = (body: any) => t.reply(String(sent.length), { status: 200, body });
  const start = (...pages: any[]) => { t.open('n', SETTINGS); ok(schema); ok({ results: pages, has_more: false }); };
  return { t, sent, timers, opened, ok, start, get model() { return model; } };
}

test('asks for a token, then a list', () => {
  const r = rig(''); r.t.open('n', SETTINGS); assert.equal(r.model.state, 'token'); assert.equal(r.sent.length, 0);
  const s = rig(); s.t.open('n', '{}'); assert.equal(s.model.state, 'list'); assert.equal(s.sent.length, 0);
});
test('loads unfinished tasks with due dates and kinds', () => {
  const r = rig(); r.start(page('p1', 'To do', '2027-01-01'), page('p2', 'Doing'));
  assert.equal(r.sent[0].path, `/v1/data_sources/${LIST}`);
  assert.deepEqual(r.sent[1].body, { page_size: 50, filter: { and: [{ property: 'st', status: { does_not_equal: 'Done' } }, { property: 'kind', select: { does_not_equal: 'Private' } }] }, sorts: [{ property: 'due', direction: 'ascending' }] });
  assert.equal(r.model.state, 'ready'); assert.equal(r.model.rows[0]!.title, 'Task p1');
  assert.equal(r.model.rows[0]!.detail, 'Yesterday · Errand'); assert.equal(r.model.rows[0]!.due, 'late');
});
test('ticking saves Done, and undo restores the earlier status', () => {
  const r = rig(); r.start(page('p1', 'Doing'));
  r.t.action('n', 'tick:p1');
  assert.deepEqual(r.sent[2], { method: 'patch', path: '/v1/pages/p1', body: { properties: { st: { status: { name: 'Done' } } } } });
  r.t.action('n', 'tick:p1'); assert.equal(r.sent.length, 3, 'a second click sends nothing');
  r.ok({}); assert.equal(r.model.rows[0]!.done, true); assert.deepEqual(r.timers, ['expire|n|p1']);
  r.t.action('n', 'undo:p1'); assert.deepEqual(r.sent[3].body, { properties: { st: { status: { name: 'Doing' } } } });
  r.ok({}); assert.equal(r.model.rows[0]!.done, false);
});
test('a failed tick puts the task back and says so', () => {
  const r = rig(); r.start(page('p1')); r.t.action('n', 'tick:p1'); r.t.reply('3', { status: 403, body: {} });
  assert.equal(r.model.rows[0]!.done, false); assert.match(r.model.message!, /^Not saved/);
});
test('a list read before the save cannot bring a ticked task back', () => {
  const r = rig(); r.start(page('p1'));
  r.t.refreshAll(); r.t.action('n', 'tick:p1'); r.t.reply('4', { status: 200, body: {} });
  r.t.timer('expire|n|p1'); r.t.reply('3', { status: 200, body: { results: [page('p1')] } });
  assert.equal(r.model.rows[0]!.done, true, 'the older answer is not trusted');
  assert.equal(r.sent.length, 5, 'a newer read follows'); r.ok({ results: [] }); assert.equal(r.model.rows.length, 0);
});
test('adds a task to the list', () => {
  const r = rig(); r.start(); r.t.action('n', 'add', '  '); assert.equal(r.sent.length, 2);
  r.t.action('n', 'add', ' Buy paper ');
  assert.deepEqual(r.sent[2], { method: 'post', path: '/v1/pages', body: { parent: { type: 'data_source_id', data_source_id: LIST }, properties: { title: { title: [{ text: { content: 'Buy paper' } }] } } } });
  r.ok({}); assert.equal(r.sent[3].path, `/v1/data_sources/${LIST}/query`);
});
test('errors explain themselves, and keep the last tasks', () => {
  const a = rig(); a.t.open('n', SETTINGS); a.t.reply('1', { status: 404, body: {} }); a.t.reply('2', { status: 404, body: {} }); assert.equal(a.model.state, 'error'); assert.match(a.model.message!, /Share the list/);
  const b = rig(); b.start(page('p1')); b.t.refreshAll(); b.t.reply('3', { error: 'x' }); assert.equal(b.model.state, 'ready'); assert.equal(b.model.rows.length, 1);
  b.t.refreshAll(); assert.equal(b.sent.length, 4, 'it keeps trying');
});
test('a token typed in the widget is saved and used, and a refused one is asked for again', () => {
  const r = rig(''); r.t.open('n', SETTINGS); r.t.action('n', 'token', ' abc '); assert.equal(r.sent.length, 1);
  r.t.reply('1', { status: 401, body: {} }); assert.equal(r.model.state, 'token'); assert.match(r.model.message!, /refused/);
  r.t.refreshAll(); assert.equal(r.sent.length, 1, 'a refused token is not sent again');
  r.t.action('n', 'token', 'def'); assert.equal(r.sent.length, 2);
});
test("a database's link leads to its data source", () => {
  const r = rig(); r.t.open('n', JSON.stringify({ list: `https://www.notion.so/me/Bad-${LIST}?v=ffffffffffffffffffffffffffffffff` }));
  r.t.reply('1', { status: 404, body: {} }); assert.equal(r.sent[1].path, `/v1/databases/${LIST}`);
  r.ok({ data_sources: [{ id: 'src' }] }); assert.equal(r.sent[2].path, '/v1/data_sources/src');
  r.ok(schema); assert.equal(r.sent[3].path, '/v1/data_sources/src/query'); r.ok({ results: [] }); assert.equal(r.model.state, 'ready');
});
test('opens only Notion pages', () => {
  const r = rig(); r.start(page('p1'), { ...page('p2'), url: 'https://evil.example/notion.so/' });
  r.t.action('n', 'open:p1'); r.t.action('n', 'open:p2'); assert.deepEqual(r.opened, ['https://www.notion.so/p1']);
});
test('answers for a closed or reconfigured widget are dropped', () => {
  const r = rig(); r.t.open('n', SETTINGS); r.t.open('n', JSON.stringify({ list: LIST })); r.t.reply('1', { status: 500, body: {} }); assert.equal(r.model.state, 'loading');
  r.t.close('n'); r.t.reply('2', { status: 200, body: schema }); assert.equal(r.sent.length, 2);
});
test('options, missing columns and local days', () => {
  assert.equal(readOptions(JSON.stringify({ list: 'collection://01234567-89ab-cdef-0123-456789abcdef' })).list, LIST);
  assert.throws(() => readSchema(schema, readOptions(JSON.stringify({ list: LIST, due: 'nope' }))), /No date column/);
  const late = Date.parse('2027-01-01T22:30:00Z'); // already 2 January three hours east
  assert.equal(dueText('2027-01-02', late, 3).text, 'Today'); assert.equal(dueText('2027-01-02', late, 0).text, 'Tomorrow');
  assert.equal(dueText('2028-03-09', late, 3).text, '9 Mar 2028');
});
test('text survives the trip as UTF-8', () => {
  const s = 'مرحبا ✅ 🏢 é'.repeat(900); assert.equal(decode(encode(s)), s); assert.deepEqual(encode(s), new TextEncoder().encode(s));
});
