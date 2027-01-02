// The Notion tasks widget without any Glaze import, so it can be tested with a fake host.
export type Method = 'get' | 'post' | 'patch';
export interface Host {
  token(): string | undefined;
  saveToken(token: string): void;
  /** Starts a request; its answer comes to `Tasks.reply` with the returned id. */
  send(method: Method, path: string, body?: unknown): string;
  open(url: string): void;
  draw(instance: string, model: Model): void;
  after(id: string, ms: number): void;
  now(): number;
}
export interface Row { id: string; title: string; detail: string; due: 'late' | 'today' | 'soon' | 'none'; tag?: string; done: boolean; busy: boolean }
export interface Model { state: 'token' | 'list' | 'loading' | 'ready' | 'error'; rows: Row[]; message?: string; more: boolean }
export type Answer = { status: number; body: any } | { error: string };

interface Options { list: string; due: string; kind: string; hideKind: string; offset: number }
interface Schema { title: string; due?: string; kind?: { id: string; type: string }; done: { id: string; type: 'status' | 'checkbox'; finished: string[]; target: string } }
interface Task { id: string; title: string; url: string; due?: string; status?: string; kind?: string }
/** A task ticked here. It stays, with Undo, until it has expired and Notion's own list was read after the save. */
interface Ticked { task: Task; state: 'saving' | 'saved' | 'undoing'; savedAt: number; expired: boolean }
interface Instance {
  id: string; options: Options; source: string; refused: boolean; schema?: Schema; tasks?: Task[]; ticked: Map<string, Ticked>;
  message?: string; more: boolean; loading: boolean; again: boolean; generation: number;
}
type Pending = { instance: string; generation: number; sent: number } & (
  | { what: 'schema' } | { what: 'database' } | { what: 'query' } | { what: 'add' } | { what: 'tick' | 'undo'; task: string });

export const KEEP_MS = 8000;
const PAGE = 50;
const words = (parts: any[] | undefined) => (parts ?? []).map(p => p.plain_text ?? '').join('').trim();

export function readOptions(json: string): Options {
  const o = JSON.parse(json || '{}');
  // A pasted link works as well as a bare id; the first id in a link is the database, a later one its view.
  const id = /(?<![0-9a-f])(?:[0-9a-f]{32}|[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12})(?![0-9a-f])/i;
  const list = (id.exec(String(o.list ?? ''))?.[0] ?? '').replace(/-/g, '').toLowerCase();
  const offset = Number(o['utc-offset'] ?? 0);
  return { list, due: String(o.due ?? '').trim(), kind: String(o.kind ?? '').trim(), hideKind: String(o['hide-kind'] ?? '').trim(), offset: Number.isFinite(offset) ? offset : 0 };
}

export function readSchema(body: any, options: Options): Schema {
  const all = Object.entries<any>(body?.properties ?? {});
  const byType = (type: string) => all.find(([, p]) => p.type === type)?.[1];
  const named = (name: string) => all.find(([n]) => n === name)?.[1];
  const title = byType('title');
  if (!title) throw new Error('This list has no title column');
  const status = byType('status');
  const checkbox = byType('checkbox');
  let done: Schema['done'];
  if (status) {
    const groups: any[] = status.status?.groups ?? [];
    const options: any[] = status.status?.options ?? [];
    // Notion always orders the groups To-do, In progress, Complete; their names can be changed.
    const ids: string[] = (groups.find(g => /complete|done/i.test(g.name)) ?? groups[groups.length - 1])?.option_ids ?? [];
    const finished = ids.map(id => options.find(o => o.id === id)?.name).filter(Boolean);
    if (finished.length === 0) throw new Error('The status column has no finished option');
    done = { id: status.id, type: 'status', finished, target: finished.find((n: string) => /^(done|complete)/i.test(n)) ?? finished[0] };
  } else if (checkbox) done = { id: checkbox.id, type: 'checkbox', finished: [], target: '' };
  else throw new Error('This list has no status or checkbox column');
  const due = options.due ? named(options.due) : byType('date');
  if (options.due && due?.type !== 'date') throw new Error(`No date column called "${options.due}"`);
  const kind = options.kind ? named(options.kind) : undefined;
  if (options.kind && !['select', 'status'].includes(kind?.type)) throw new Error(`No select column called "${options.kind}"`);
  return { title: title.id, due: due?.id, kind: kind && { id: kind.id, type: kind.type }, done };
}

export function queryBody(schema: Schema, options: Options): unknown {
  const and: any[] = schema.done.type === 'checkbox'
    ? [{ property: schema.done.id, checkbox: { equals: false } }]
    : schema.done.finished.map(name => ({ property: schema.done.id, status: { does_not_equal: name } }));
  if (schema.kind && options.hideKind) and.push({ property: schema.kind.id, [schema.kind.type]: { does_not_equal: options.hideKind } });
  return { page_size: PAGE, filter: { and }, ...(schema.due ? { sorts: [{ property: schema.due, direction: 'ascending' }] } : {}) };
}

function readTask(page: any, schema: Schema): Task {
  const by = (id?: string) => id === undefined ? undefined : Object.values<any>(page.properties ?? {}).find(p => p.id === id);
  const kind = by(schema.kind?.id);
  return {
    id: page.id, url: page.url ?? '', title: words(by(schema.title)?.title) || 'Untitled',
    due: by(schema.due)?.date?.start, status: by(schema.done.id)?.status?.name, kind: kind?.[kind.type]?.name,
  };
}

const MONTHS = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];
export function dueText(due: string | undefined, now: number, offset: number): { text: string; due: Row['due'] } {
  if (!due) return { text: '', due: 'none' };
  const local = (ms: number) => new Date(ms + offset * 3600000).toISOString().slice(0, 10);
  const day = due.length > 10 ? local(Date.parse(due)) : due;
  const days = Math.round((Date.parse(day) - Date.parse(local(now))) / 86400000);
  if (days < 0) return { text: days === -1 ? 'Yesterday' : `${-days} days late`, due: 'late' };
  if (days === 0) return { text: 'Today', due: 'today' };
  if (days === 1) return { text: 'Tomorrow', due: 'soon' };
  const [y, m, d] = day.split('-').map(Number) as [number, number, number];
  return { text: `${d} ${MONTHS[m - 1]}${y === Number(local(now).slice(0, 4)) ? '' : ` ${y}`}`, due: 'soon' };
}

function problem(answer: Answer): string | undefined {
  if ('error' in answer) return "Can't reach Notion";
  if (answer.status >= 200 && answer.status < 300) return undefined;
  switch (answer.status) {
    case 401: return 'Notion refused the token';
    case 403: return "The connection isn't allowed to do that";
    case 404: return 'Share the list with your Notion connection';
    case 429: return 'Notion is busy, trying again soon';
    default: return `Notion answered with error ${answer.status}`;
  }
}

export class Tasks {
  private instances = new Map<string, Instance>();
  private pending = new Map<string, Pending>();
  private clock = 0;
  private host: Host;
  constructor(host: Host) { this.host = host; }

  open(id: string, settings: string): void {
    const options = readOptions(settings);
    const old = this.instances.get(id);
    if (old && JSON.stringify(old.options) === JSON.stringify(options)) return this.draw(old);
    const made: Instance = { id, options, source: options.list, refused: false, ticked: new Map(), more: false, loading: false, again: false, generation: (old?.generation ?? 0) + 1 };
    this.instances.set(id, made);
    this.refresh(made);
  }
  close(id: string): void { this.instances.delete(id); }
  refreshAll(): void { for (const i of this.instances.values()) this.refresh(i); }

  action(id: string, action: string, value?: string): void {
    const i = this.instances.get(id);
    if (!i) return;
    const [verb, task = ''] = action.split(':');
    if (verb === 'refresh') { i.schema = undefined; i.source = i.options.list; i.refused = false; this.refresh(i); }
    else if (verb === 'token' && value?.trim()) {
      this.host.saveToken(value.trim());
      for (const each of this.instances.values()) { each.refused = false; each.message = undefined; this.refresh(each); }
    }
    else if (verb === 'add') this.add(i, (value ?? '').trim());
    else if (verb === 'tick') this.tick(i, task);
    else if (verb === 'undo') this.undo(i, task);
    else if (verb === 'open') {
      const url = (i.tasks?.find(t => t.id === task) ?? i.ticked.get(task)?.task)?.url ?? '';
      if (/^https:\/\/([a-z0-9-]+\.)?notion\.(so|com)\//.test(url)) this.host.open(url);
    }
  }

  timer(name: string): void {
    const [kind, id = '', task = ''] = name.split('|');
    const i = this.instances.get(id);
    const ticked = i?.ticked.get(task);
    if (kind !== 'expire' || !i || !ticked) return;
    ticked.expired = true;
    if (ticked.state === 'saved') this.refresh(i);
  }

  private send(i: Instance, method: Method, path: string, body: unknown, what: any): void {
    this.pending.set(this.host.send(method, path, body), { instance: i.id, generation: i.generation, sent: ++this.clock, ...what });
  }

  private refresh(i: Instance): void {
    if (!this.host.token() || !i.options.list || i.refused) return this.draw(i);
    if (i.loading) { i.again = true; return; }
    i.loading = true;
    if (!i.schema) this.send(i, 'get', `/v1/data_sources/${i.source}`, undefined, { what: 'schema' });
    else this.query(i);
    if (!i.tasks) this.draw(i);
  }
  private query(i: Instance): void {
    this.send(i, 'post', `/v1/data_sources/${i.source}/query`, queryBody(i.schema!, i.options), { what: 'query' });
  }
  private settle(i: Instance): void {
    i.loading = false;
    this.draw(i);
    if (i.again) { i.again = false; this.refresh(i); }
  }

  private setDone(i: Instance, task: Task, done: boolean, what: 'tick' | 'undo'): void {
    const d = i.schema!.done;
    const value = d.type === 'checkbox' ? { checkbox: done } : { status: done ? { name: d.target } : task.status ? { name: task.status } : null };
    this.send(i, 'patch', `/v1/pages/${task.id}`, { properties: { [d.id]: value } }, { what, task: task.id });
  }
  private tick(i: Instance, id: string): void {
    const task = i.tasks?.find(t => t.id === id);
    if (!task || !i.schema || i.ticked.has(id)) return;
    i.message = undefined;
    i.ticked.set(id, { task, state: 'saving', savedAt: 0, expired: false });
    this.setDone(i, task, true, 'tick');
    this.draw(i);
  }
  private undo(i: Instance, id: string): void {
    const ticked = i.ticked.get(id);
    if (ticked?.state !== 'saved' || !i.schema) return;
    ticked.state = 'undoing';
    this.setDone(i, ticked.task, false, 'undo');
    this.draw(i);
  }
  private add(i: Instance, title: string): void {
    if (!title || !i.schema) return;
    i.message = 'Adding…';
    const body = { parent: { type: 'data_source_id', data_source_id: i.source }, properties: { [i.schema.title]: { title: [{ text: { content: title.slice(0, 2000) } }] } } };
    this.send(i, 'post', '/v1/pages', body, { what: 'add' });
    this.draw(i);
  }

  reply(id: string, answer: Answer): void {
    const p = this.pending.get(id);
    this.pending.delete(id);
    const i = p && this.instances.get(p.instance);
    if (!p || !i || i.generation !== p.generation) return;
    const wrong = problem(answer);
    const body = 'body' in answer ? answer.body : undefined;
    if ('status' in answer && answer.status === 401) i.refused = true;
    // Links name the database; its tasks are in a data source with an id of its own.
    if (p.what === 'schema' && 'status' in answer && answer.status === 404 && i.source === i.options.list)
      return this.send(i, 'get', `/v1/databases/${i.options.list}`, undefined, { what: 'database' });
    if (p.what === 'database') {
      const source = wrong ? undefined : body?.data_sources?.[0]?.id;
      if (source) { i.source = source; return this.send(i, 'get', `/v1/data_sources/${source}`, undefined, { what: 'schema' }); }
      i.message = wrong ?? 'This database has no list of its own';
      return this.settle(i);
    }
    if (p.what === 'schema' || p.what === 'query') {
      i.message = wrong;
      if (!wrong) {
        try {
          if (p.what === 'schema') { i.schema = readSchema(body, i.options); return this.query(i); }
          const schema = i.schema;
          if (!schema) { i.again = true; return this.settle(i); }
          for (const [task, t] of i.ticked) if (t.state === 'saved' && t.expired && p.sent > t.savedAt) i.ticked.delete(task);
          i.tasks = (body.results ?? []).map((page: any) => readTask(page, schema));
          i.more = !!body.has_more;
        } catch (error) { i.message = error instanceof Error ? error.message : String(error); }
      }
      return this.settle(i);
    }
    if (p.what === 'add') {
      i.message = wrong && `Not added. ${wrong}`;
      this.draw(i);
      if (!wrong) this.refresh(i);
      return;
    }
    const ticked = i.ticked.get(p.task);
    if (!ticked) return;
    if (p.what === 'tick') {
      if (wrong) { i.ticked.delete(p.task); i.message = `Not saved. ${wrong}`; }
      else { ticked.state = 'saved'; ticked.savedAt = ++this.clock; this.host.after(`expire|${i.id}|${p.task}`, KEEP_MS); }
    } else if (wrong) {
      ticked.state = 'saved'; ticked.expired = false; i.message = `Not undone. ${wrong}`;
      this.host.after(`expire|${i.id}|${p.task}`, KEEP_MS);
    } else {
      i.ticked.delete(p.task);
      if (i.tasks && !i.tasks.some(t => t.id === p.task)) i.tasks.unshift(ticked.task);
      this.refresh(i);
    }
    this.draw(i);
  }

  private draw(i: Instance): void {
    const state: Model['state'] = !this.host.token() || i.refused ? 'token' : !i.options.list ? 'list' : i.tasks ? 'ready' : i.message && !i.loading ? 'error' : 'loading';
    const tasks = [...(i.tasks ?? [])];
    for (const t of i.ticked.values()) if (!tasks.some(x => x.id === t.task.id)) tasks.unshift(t.task);
    const rows = tasks.map((t): Row => {
      const ticked = i.ticked.get(t.id);
      const due = dueText(t.due, this.host.now(), i.options.offset);
      return {
        id: t.id, title: t.title, due: due.due, done: !!ticked && ticked.state !== 'undoing', busy: !!ticked && ticked.state !== 'saved',
        detail: [due.text, t.kind].filter(Boolean).join(' · '), tag: t.status,
      };
    });
    this.host.draw(i.id, { state, rows, message: i.message, more: i.more });
  }
}
