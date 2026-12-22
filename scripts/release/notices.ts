// Writes THIRD-PARTY-NOTICES-crates.md: every crate in the shipped programs and plugins, with the
// licence text each one ships under. Needs cargo-about (`cargo install cargo-about`).
//   cargo fetch --locked            # once per lockfile, so the run below stays offline
//   bun scripts/release/notices.ts
import { mkdtemp, rm } from "node:fs/promises"
import { availableParallelism, tmpdir } from "node:os"
import { join, resolve } from "node:path"

const repo = resolve(import.meta.dir, "../..")

// What build-release.ps1 puts in the bundle. A plugin's component has a manifest of its own.
const manifests = [
	..."app-styler assistant capture core files index media native-host photos plugins session shell studio tasks wallpaper"
		.split(" ")
		.map((name) => `crates/${name}`),
	..."discord docker grok hello obs rss t3 tailscale weather weather/component".split(" ").map((name) => `plugins/${name}`),
]

type Package = { name: string; version: string; repository: string | null; source: string | null; license: string | null }
type About = {
	crates: { package: Package; license: string }[]
	licenses: { name: string; id: string; text: string; used_by: { crate: Package }[] }[]
}

const label = (crate: Package) => `${crate.name} ${crate.version}`
const byText = (a: string, b: string) => (a < b ? -1 : a > b ? 1 : 0)
// Glaze's own crates are under LICENSE; stillkit and what it carries are added below.
const ours = (crate: Package) => crate.source === null || /^(glaze|stillkit)/.test(crate.name)

const scratch = await mkdtemp(join(tmpdir(), "glaze-notices-"))
const collect = async (folder: string, i: number): Promise<About> => {
	const out = join(scratch, `${i}.json`)
	const run = Bun.spawn(
		[
			"cargo-about", "generate", "--format", "json", "--offline", "--locked",
			"--config", join(repo, "scripts/release/about.toml"),
			"--manifest-path", join(repo, folder, "Cargo.toml"),
			"--output-file", out,
		],
		{ cwd: repo, stdout: "ignore", stderr: "pipe" },
	)
	const [log, code] = await Promise.all([new Response(run.stderr).text(), run.exited])
	if (code !== 0) throw new Error(`cargo-about failed for ${folder}\n${log}`)
	return Bun.file(out).json()
}

const reports: About[] = []
try {
	const queue = manifests.entries()
	const worker = async () => {
		for (const [i, folder] of queue) reports[i] = await collect(folder, i)
	}
	await Promise.all(Array.from({ length: Math.max(2, availableParallelism() / 2) }, worker))
} finally {
	await rm(scratch, { recursive: true, force: true })
}

const crates = new Map<string, { crate: Package; license: string }>()
const texts = new Map<string, { title: string; text: string; users: Set<string> }>()
for (const report of reports) {
	for (const { package: crate, license } of report.crates) {
		if (!ours(crate)) crates.set(label(crate), { crate, license: crate.license?.replace(/\s*\/\s*/g, " OR ") ?? license })
	}
	for (const { name, id, text, used_by } of report.licenses) {
		const users = used_by.map(({ crate }) => crate).filter((crate) => !ours(crate))
		if (users.length === 0) continue
		const body = text.replaceAll("\r\n", "\n").trim()
		const key = `${id}\n${body.replace(/\s+/g, " ")}`
		const entry = texts.get(key) ?? { title: `${name} (${id})`, text: body, users: new Set<string>() }
		for (const crate of users) entry.users.add(label(crate))
		texts.set(key, entry)
	}
}

// stillkit builds from the sibling checkout here, so cargo-about sees it, and what it carries, as
// local code. Both are other projects to anyone reading the bundle.
const stillkit = resolve(repo, "../stillkit")
const beside = [
	{ name: "stillkit", version: "0.0.1", repository: "https://github.com/Snowy7/stillkit", license: "MIT", files: { "LICENSE": "MIT License (MIT)" } },
	{
		name: "liquid-rust (as stillkit-glass)",
		version: "0.2.5",
		repository: "https://github.com/al1h3n/liquid-rust",
		license: "MIT OR Apache-2.0",
		files: {
			"crates/stillkit-glass/LICENSE-APACHE": "Apache License 2.0 (Apache-2.0)",
			"crates/stillkit-glass/LICENSE-MIT": "MIT License (MIT)",
		},
	},
]
for (const { files, ...crate } of beside) {
	crates.set(label({ ...crate, source: null }), { crate: { ...crate, source: null }, license: crate.license })
	for (const [file, title] of Object.entries(files)) {
		const text = (await Bun.file(join(stillkit, file)).text()).replaceAll("\r\n", "\n").trim()
		texts.set(`${crate.name} ${file}`, { title, text, users: new Set([label({ ...crate, source: null })]) })
	}
}

const covered = new Set([...texts.values()].flatMap(({ users }) => [...users]))
const bare = [...crates.keys()].filter((name) => !covered.has(name))
if (bare.length > 0) throw new Error(`No licence text for ${bare.join(", ")}`)

const expressions = new Map<string, number>()
for (const { license } of crates.values()) expressions.set(license, (expressions.get(license) ?? 0) + 1)

const version = (await new Response(Bun.spawn(["cargo-about", "--version"]).stdout).text()).trim()
const rows = [...crates.values()].sort((a, b) => byText(label(a.crate), label(b.crate)))
const blocks = [...texts.values()].map((entry) => ({ ...entry, users: [...entry.users].sort(byText).join(", ") }))
blocks.sort((a, b) => byText(a.title, b.title) || byText(a.users, b.users))

await Bun.write(
	join(repo, "THIRD-PARTY-NOTICES-crates.md"),
	`# Third-party notices: Rust crates

Every Rust crate compiled into Glaze's shipped programs and plugins, with the licence text each one
ships under. Build-only and test-only dependencies are not included. Glaze's own crates are not
listed; see [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md).

Generated ${new Date().toISOString().slice(0, 10)} by \`scripts/release/notices.ts\` (${version}) from the lockfiles at this
commit. Where a crate offers a choice of licences (for example \`MIT OR Apache-2.0\`), Glaze uses it
under any one of them.

## Summary (${crates.size} crates)

| Licence expression | Crates |
|---|---:|
${[...expressions].sort((a, b) => b[1] - a[1] || byText(a[0], b[0])).map(([name, count]) => `| ${name} | ${count} |`).join("\n")}

## Crates

| Crate | Version | Licence |
|---|---|---|
${rows.map(({ crate, license }) => `| ${crate.repository ? `[${crate.name}](${crate.repository})` : crate.name} | ${crate.version} | ${license} |`).join("\n")}

## Licence texts

${blocks.map(({ title, text, users }) => `### ${title}\n\nUsed by: ${users}\n\n\`\`\`\`text\n${text}\n\`\`\`\`\n`).join("\n")}`,
)
console.log(`${crates.size} crates, ${blocks.length} licence texts`)
