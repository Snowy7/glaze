import { capabilityError, definePlugin, http, launch, Role, secrets, timers, Tone, ui, View } from '@glaze/plugin-sdk';
import { type Answer, type Model, type Row, Tasks } from './core.ts';
import { decode, encode } from './text.ts';

const EVERY_MS = 60_000;
const TONES = { late: Tone.Destructive, today: Tone.Warning, soon: undefined, none: undefined };

function row(r: Row): View {
  const label = r.done ? 'Undo' : 'Mark as done';
  return new View({ tag: 'row', val: 4 }, [
    new View({ tag: 'icon-button', val: { icon: r.done ? 'refresh' : 'check', label, action: `${r.done ? 'undo' : 'tick'}:${r.id}`, enabled: !r.busy } }),
    new View({ tag: 'item', val: {
      title: r.title, detail: r.done ? (r.busy ? 'Saving…' : 'Done. Undo on the left') : r.detail || undefined,
      tag: r.done ? 'Done' : r.due === 'late' ? 'Late' : r.due === 'today' ? 'Today' : r.tag,
      tone: r.done ? Tone.Positive : TONES[r.due], action: `open:${r.id}`, nested: false,
    } }),
  ]);
}
function body(m: Model): View {
  switch (m.state) {
    case 'token': return new View({ tag: 'stack', val: 6 }, [
      View.empty('tasks', 'Connect Notion', m.message ?? 'Paste the token of a Notion connection that can see your list'),
      new View({ tag: 'field', val: { placeholder: 'Notion token', action: 'token' } }),
    ]);
    case 'list': return View.empty('tasks', 'Choose a task list', "Paste your list's link in the widget's settings");
    case 'loading': return View.empty('tasks', 'Loading', 'Getting your tasks from Notion');
    case 'error': return View.empty('warning', m.message ?? 'Something went wrong', 'Use the refresh button to try again');
  }
  const list = m.rows.length
    ? new View({ tag: 'scroll', val: { id: 'tasks', onReachEnd: undefined } }, [new View({ tag: 'list', val: 2 }, m.rows.map(row))])
    : View.empty('check', 'All done', 'No unfinished tasks');
  return new View({ tag: 'stack', val: 6 }, [new View({ tag: 'field', val: { placeholder: 'Add a task', action: 'add' } }), list]);
}

const tasks = new Tasks({
  token() { try { return secrets.get('token') || undefined; } catch { return undefined; } },
  saveToken(token) { secrets.set('token', token); },
  send(method, path, json) {
    const headers = [
      { name: 'Authorization', value: `Bearer ${secrets.get('token') ?? ''}` },
      { name: 'Notion-Version', value: '2025-09-03' },
      { name: 'Content-Type', value: 'application/json' },
    ];
    return String(http.fetch({ method, url: `https://api.notion.com${path}`, headers, body: json === undefined ? undefined : encode(JSON.stringify(json)), timeoutMs: 20_000 }));
  },
  open(url) { launch.open(url); },
  draw(instance, model) {
    const face = body(model).face();
    face.refresh = model.state !== 'token';
    const late = model.rows.filter(r => r.due === 'late' && !r.done).length;
    const open = model.rows.filter(r => !r.done).length;
    if (model.state === 'ready') face.footer = model.message ?? `${open}${model.more ? '+' : ''} to do${late ? `, ${late} late` : ''}`;
    ui.setView(instance, face);
  },
  after(id, ms) { timers.after(id, ms); },
  now: () => Date.now(),
});

function answer(outcome: { tag: 'ok'; val: { status: number; body: Uint8Array } } | { tag: 'err'; val: unknown }): Answer {
  if (outcome.tag === 'err') return { error: capabilityError(outcome.val)?.val ?? 'failed' };
  let body: unknown;
  try { body = JSON.parse(decode(outcome.val.body)); } catch { if (outcome.val.status < 300) return { error: 'unreadable answer' }; }
  return { status: outcome.val.status, body };
}

export const lifecycle = definePlugin({
  init() { timers.every('refresh', EVERY_MS); },
  onEvent(event) {
    switch (event.tag) {
      case 'open': case 'resize': case 'options': tasks.open(event.val.instance, event.val.settings); break;
      case 'close': tasks.close(event.val); break;
      case 'action': tasks.action(event.val.instance, event.val.action, event.val.value); break;
      case 'timer': if (event.val === 'refresh') tasks.refreshAll(); else tasks.timer(event.val); break;
      case 'resume': tasks.refreshAll(); break;
      case 'http': tasks.reply(String(event.val.id), answer(event.val.outcome)); break;
    }
  },
});
