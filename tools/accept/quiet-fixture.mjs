// Deterministically materialize an explicitly supplied, isolated fixture under
// target/quiet-accept/appdata/semantics. Source trees are read-only inputs. This module never
// launches a process and never guesses a production SPT or profile location.
import fs from 'node:fs'
import path from 'node:path'
import crypto from 'node:crypto'
import { pipeline } from 'node:stream/promises'
import { Transform } from 'node:stream'
import { REPO_ROOT, RUNTIME, APP_DATA_DIR, assertInsideRuntime } from './quiet-build.mjs'

export const FIXTURE_SCHEMA = 'phx.quiet-fixture.v1'
export const SEMANTICS_ROOT = path.join(APP_DATA_DIR, 'semantics')
export const STAGED_RUNTIME = path.join(SEMANTICS_ROOT, 'SPT_Runtime')

const MAX_COPY_FILES = 100000
const SAFE_NAME = /^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$/
const SAFE_ID = /^[A-Za-z0-9._-]+$/
const ALLOWED_ROOT_KEYS = new Set(['schema', 'name', 'description', 'sourceRoot', 'copies', 'config', 'settings'])
const ALLOWED_CONFIG_KEYS = new Set(['splashSeen', 'onboarded', 'currentProfile'])

function isPlainObject(value) {
  return value !== null && typeof value === 'object' && !Array.isArray(value)
}

function sha256(data) {
  return crypto.createHash('sha256').update(data).digest('hex')
}

function isSameOrInside(parent, candidate) {
  const rel = path.relative(path.resolve(parent), path.resolve(candidate))
  return rel === '' || (!rel.startsWith('..') && !path.isAbsolute(rel))
}

function slash(p) { return p.replace(/\\/g, '/') }

/** Mirrors src-tauri/src/server.rs::normalize_path/id_for. Used only to construct config.json. */
export function serverIdForPath(root) {
  const normalized = String(root).trim().replace(/\//g, '\\').toLowerCase()
  return crypto.createHash('sha1').update(normalized, 'utf8').digest('hex').slice(0, 12)
}

/**
 * Fixture manifests and their source trees are confined to explicit staging locations.
 * A junction to a live SPT directory therefore fails the realpath check instead of being read.
 */
function allowedReadRoot(realPath, label) {
  const acceptRoot = fs.realpathSync.native(path.join(REPO_ROOT, 'tools', 'accept'))
  const fixturesRoot = path.join(acceptRoot, 'fixtures')
  const runtimeReal = fs.realpathSync.native(RUNTIME)
  if (isSameOrInside(fixturesRoot, realPath)) return
  if (!isSameOrInside(runtimeReal, realPath) || path.resolve(realPath) === path.resolve(runtimeReal)) {
    throw new Error(`${label} must be an explicitly prepared isolated copy under tools/accept/fixtures or src-tauri/target/quiet-accept/fixture*/seed*/baseline* (got ${realPath})`)
  }
  const rel = path.relative(runtimeReal, realPath)
  const first = rel.split(path.sep)[0]
  if (!/^(fixture|fixtures|seed|baseline)[A-Za-z0-9._-]*$/i.test(first)) {
    throw new Error(`${label} is not in a dedicated fixture directory (allowed RUNTIME children: fixture*, fixtures*, seed*, baseline*; got ${realPath})`)
  }
}

function assertManifestLocation(realPath) {
  const acceptRoot = fs.realpathSync.native(path.join(REPO_ROOT, 'tools', 'accept'))
  const runtimeReal = fs.realpathSync.native(RUNTIME)
  if (!isSameOrInside(acceptRoot, realPath) && !isSameOrInside(runtimeReal, realPath)) {
    throw new Error(`fixture manifest must live under tools/accept or src-tauri/target/quiet-accept (got ${realPath})`)
  }
  if (isSameOrInside(APP_DATA_DIR, realPath)) {
    throw new Error('fixture manifest cannot live in the ephemeral appdata directory that --fresh-data clears')
  }
}

function relativeMember(raw, label, { allowDot = false } = {}) {
  if (typeof raw !== 'string' || !raw || raw.includes('\0')) throw new Error(`${label} must be a non-empty relative path`)
  if (path.isAbsolute(raw) || path.win32.isAbsolute(raw) || /^[A-Za-z]:/.test(raw)) throw new Error(`${label} must be relative, not absolute: ${raw}`)
  const normalized = path.posix.normalize(slash(raw)).replace(/\/+$/, '')
  if (normalized === '..' || normalized.startsWith('../') || normalized.startsWith('/')) throw new Error(`${label} escapes its root: ${raw}`)
  if (normalized === '.' && !allowDot) throw new Error(`${label} cannot be the root itself`)
  if (normalized.split('/').some((part) => part === '..' || part.includes(':'))) throw new Error(`${label} contains an unsafe path component: ${raw}`)
  return normalized || '.'
}

function validateSettings(value) {
  if (!isPlainObject(value)) throw new Error('fixture settings must be a JSON object')
  try {
    const text = JSON.stringify(value)
    if (text.length > 1024 * 1024) throw new Error('fixture settings exceed 1 MiB')
  } catch (err) {
    if (err.message?.includes('fixture settings exceed')) throw err
    throw new Error(`fixture settings must be JSON serializable: ${err.message}`)
  }
}

/**
 * Read and validate a fixture manifest without writing anything. Call before acquiring the lock
 * for usage errors, then pass the returned plan to materializeFixture inside the lock.
 */
export function loadFixtureManifest(manifestPath) {
  if (!fs.existsSync(manifestPath)) throw new Error(`fixture manifest not found: ${manifestPath}`)
  const manifestReal = fs.realpathSync.native(manifestPath)
  if (!fs.statSync(manifestReal).isFile()) throw new Error(`fixture manifest is not a regular file: ${manifestReal}`)
  assertManifestLocation(manifestReal)
  let raw
  try { raw = JSON.parse(fs.readFileSync(manifestReal, 'utf8')) } catch (err) { throw new Error(`fixture manifest is not valid JSON: ${err.message}`) }
  if (!isPlainObject(raw)) throw new Error('fixture manifest must be a JSON object')
  if (raw.schema !== FIXTURE_SCHEMA) throw new Error(`fixture manifest schema must be ${FIXTURE_SCHEMA}`)
  for (const key of Object.keys(raw)) if (!ALLOWED_ROOT_KEYS.has(key)) throw new Error(`unknown fixture manifest key: ${key}`)
  if (typeof raw.name !== 'string' || !SAFE_NAME.test(raw.name)) throw new Error('fixture name must match ^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$')
  if (raw.description !== undefined && typeof raw.description !== 'string') throw new Error('fixture description must be a string')
  if (typeof raw.sourceRoot !== 'string' || !raw.sourceRoot.trim()) throw new Error('fixture sourceRoot must name an explicit isolated copy directory')

  // Relative sourceRoot is resolved from the repository root (not from the manifest directory),
  // so the documented "src-tauri/target/quiet-accept/fixture" form works for manifests in tools/accept.
  const candidateSource = path.isAbsolute(raw.sourceRoot) ? raw.sourceRoot : path.resolve(REPO_ROOT, raw.sourceRoot)
  if (!fs.existsSync(candidateSource)) throw new Error(`fixture sourceRoot not found: ${candidateSource}`)
  if (fs.lstatSync(candidateSource).isSymbolicLink()) throw new Error(`fixture sourceRoot cannot itself be a symlink/junction: ${candidateSource}`)
  const sourceRoot = fs.realpathSync.native(candidateSource)
  if (!fs.statSync(sourceRoot).isDirectory()) throw new Error(`fixture sourceRoot is not a directory: ${sourceRoot}`)
  allowedReadRoot(sourceRoot, 'fixture sourceRoot')
  if (isSameOrInside(APP_DATA_DIR, sourceRoot)) throw new Error('fixture sourceRoot cannot be inside the ephemeral appdata directory')

  if (!Array.isArray(raw.copies) || raw.copies.length === 0) throw new Error('fixture copies must be a non-empty array of { from, to }')
  if (raw.copies.length > 128) throw new Error('fixture copies has too many entries (max 128)')
  const copies = raw.copies.map((entry, index) => {
    if (!isPlainObject(entry)) throw new Error(`fixture copies[${index}] must be an object`)
    for (const key of Object.keys(entry)) if (key !== 'from' && key !== 'to') throw new Error(`fixture copies[${index}] has unknown key: ${key}`)
    const from = relativeMember(entry.from, `copies[${index}].from`, { allowDot: true })
    const to = relativeMember(entry.to, `copies[${index}].to`)
    if (to !== 'SPT_Runtime' && !to.startsWith('SPT_Runtime/')) throw new Error(`copies[${index}].to must be SPT_Runtime or a path beneath it`)
    const absFrom = path.resolve(sourceRoot, ...from.split('/'))
    if (!isSameOrInside(sourceRoot, absFrom)) throw new Error(`copies[${index}].from escapes sourceRoot`)
    if (!fs.existsSync(absFrom)) throw new Error(`fixture copy source not found: ${absFrom}`)
    const sourceStat = fs.lstatSync(absFrom)
    if (sourceStat.isSymbolicLink()) throw new Error(`fixture copy source is a symlink/junction (refusing): ${absFrom}`)
    if (!sourceStat.isFile() && !sourceStat.isDirectory()) throw new Error(`fixture copy source must be a regular file or directory: ${absFrom}`)
    return { from, to, absFrom, kind: sourceStat.isDirectory() ? 'directory' : 'file' }
  })

  const configInput = raw.config === undefined ? {} : raw.config
  if (!isPlainObject(configInput)) throw new Error('fixture config must be an object')
  for (const key of Object.keys(configInput)) if (!ALLOWED_CONFIG_KEYS.has(key)) throw new Error(`unknown fixture config key: ${key} (server paths are generated by the runner)`)
  for (const key of ['splashSeen', 'onboarded']) if (configInput[key] !== undefined && typeof configInput[key] !== 'boolean') throw new Error(`fixture config.${key} must be boolean`)
  let currentProfile = null
  if (configInput.currentProfile !== undefined) {
    if (typeof configInput.currentProfile !== 'string') throw new Error('fixture config.currentProfile must be a profile id string')
    currentProfile = configInput.currentProfile.replace(/\.json$/i, '')
    if (!SAFE_ID.test(currentProfile) || currentProfile === '.' || currentProfile === '..') throw new Error(`fixture config.currentProfile is not a safe profile id: ${configInput.currentProfile}`)
  }
  if (raw.settings !== undefined) validateSettings(raw.settings)

  return {
    schema: FIXTURE_SCHEMA, name: raw.name, description: raw.description ?? null, manifestReal, sourceRoot, copies,
    config: { splashSeen: configInput.splashSeen ?? true, onboarded: configInput.onboarded ?? true, currentProfile },
    settings: raw.settings ?? null
  }
}

function newEvidenceFile(rel, bytes, digest, synthetic = false) {
  return { path: slash(rel), bytes, sha256: digest, ...(synthetic ? { synthetic: true } : {}) }
}

async function copyRegularFile(sourceFile, destinationFile, stageRoot, state) {
  if (state.files.length >= MAX_COPY_FILES) throw new Error(`fixture copy exceeds ${MAX_COPY_FILES} files`)
  if (!isSameOrInside(stageRoot, destinationFile)) throw new Error('internal fixture destination escaped staging root')
  fs.mkdirSync(path.dirname(destinationFile), { recursive: true })
  if (fs.existsSync(destinationFile)) throw new Error(`fixture copy destination collides with an earlier entry: ${slash(path.relative(stageRoot, destinationFile))}`)
  const hash = crypto.createHash('sha256')
  let bytes = 0
  const meter = new Transform({
    transform(chunk, _encoding, callback) {
      bytes += chunk.length
      hash.update(chunk)
      callback(null, chunk)
    }
  })
  await pipeline(fs.createReadStream(sourceFile), meter, fs.createWriteStream(destinationFile, { flags: 'wx' }))
  const record = newEvidenceFile(path.relative(stageRoot, destinationFile), bytes, hash.digest('hex'))
  state.files.push(record)
  state.bytes += bytes
}

async function copyDirectory(sourceDir, destinationDir, stageRoot, state, displayRoot) {
  if (!isSameOrInside(stageRoot, destinationDir)) throw new Error('internal fixture directory escaped staging root')
  fs.mkdirSync(destinationDir, { recursive: true })
  state.directories += 1
  const entries = fs.readdirSync(sourceDir, { withFileTypes: true }).sort((a, b) => (a.name < b.name ? -1 : a.name > b.name ? 1 : 0))
  for (const entry of entries) {
    const sourcePath = path.join(sourceDir, entry.name)
    const destinationPath = path.join(destinationDir, entry.name)
    const stat = fs.lstatSync(sourcePath)
    if (stat.isSymbolicLink()) throw new Error(`fixture source contains a symlink/junction (refusing to copy): ${displayRoot}/${slash(path.relative(sourceDir, sourcePath))}`)
    if (stat.isDirectory()) await copyDirectory(sourcePath, destinationPath, stageRoot, state, displayRoot)
    else if (stat.isFile()) await copyRegularFile(sourcePath, destinationPath, stageRoot, state)
    else throw new Error(`fixture source contains a non-regular entry (refusing to copy): ${sourcePath}`)
  }
}

function writeNewJson(file, value) {
  if (fs.existsSync(file)) throw new Error(`seeded appdata file already exists (use --fresh-data): ${file}`)
  fs.mkdirSync(path.dirname(file), { recursive: true })
  fs.writeFileSync(file, JSON.stringify(value, null, 2) + '\n', { encoding: 'utf8', flag: 'wx' })
}

/**
 * Must be called only while the runner owns single-instance.lock and after --fresh-data reset.
 * Only writes below appdata/semantics and the chosen appdata config/state/settings seed files.
 * On any error, removes its partial semantics subtree and never touches the source tree.
 */
export async function materializeFixture(plan) {
  if (!plan || plan.schema !== FIXTURE_SCHEMA || !Array.isArray(plan.copies)) throw new Error('materializeFixture needs a loaded fixture plan')
  // Re-check the source immediately before reading it. This also catches a replaced junction.
  const sourceNow = fs.realpathSync.native(plan.sourceRoot)
  if (sourceNow !== plan.sourceRoot) throw new Error('fixture sourceRoot changed after validation')
  allowedReadRoot(sourceNow, 'fixture sourceRoot')
  if (fs.existsSync(SEMANTICS_ROOT)) throw new Error(`semantics staging already exists: ${SEMANTICS_ROOT}; use --fresh-data`)
  if (!isSameOrInside(APP_DATA_DIR, SEMANTICS_ROOT)) throw new Error('internal error: semantics root is outside appdata')
  assertInsideRuntime(SEMANTICS_ROOT, 'semantics staging')
  fs.mkdirSync(SEMANTICS_ROOT, { recursive: true })
  const state = { files: [], directories: 0, bytes: 0 }
  const writtenAppFiles = []
  try {
    for (const entry of plan.copies) {
      // entry.absFrom was checked during load; realpath catches a junction swapped in since then.
      const lstat = fs.lstatSync(entry.absFrom)
      if (lstat.isSymbolicLink()) throw new Error(`fixture copy source became a symlink/junction: ${entry.absFrom}`)
      const realEntry = fs.realpathSync.native(entry.absFrom)
      if (!isSameOrInside(sourceNow, realEntry)) throw new Error(`fixture copy source resolves outside its isolated sourceRoot: ${entry.absFrom}`)
      const destination = path.resolve(STAGED_RUNTIME, ...entry.to.slice('SPT_Runtime'.length).split('/').filter(Boolean))
      if (entry.kind === 'directory') {
        if (!lstat.isDirectory()) throw new Error(`fixture copy source changed type: ${entry.absFrom}`)
        await copyDirectory(realEntry, destination, SEMANTICS_ROOT, state, entry.from)
      } else {
        if (!lstat.isFile()) throw new Error(`fixture copy source changed type: ${entry.absFrom}`)
        await copyRegularFile(realEntry, destination, SEMANTICS_ROOT, state)
      }
    }

    const runtimeDir = STAGED_RUNTIME
    // SPT.Server.exe is only an existence marker in server.rs. A selective fixture need not carry a
    // real executable; create an explicitly recorded empty marker and never launch it.
    let markerCreated = false
    const marker = path.join(runtimeDir, 'SPT.Server.exe')
    if (!fs.existsSync(marker)) {
      fs.mkdirSync(runtimeDir, { recursive: true })
      fs.writeFileSync(marker, Buffer.alloc(0), { flag: 'wx' })
      state.files.push(newEvidenceFile('SPT_Runtime/SPT.Server.exe', 0, sha256(Buffer.alloc(0)), true))
      markerCreated = true
    } else if (!fs.lstatSync(marker).isFile()) throw new Error('staged SPT.Server.exe marker is not a regular file')

    const profilesDir = path.join(runtimeDir, 'user', 'profiles')
    if (!fs.existsSync(profilesDir) || !fs.statSync(profilesDir).isDirectory()) throw new Error('fixture must stage a user/profiles directory beneath SPT_Runtime')
    const profileIds = fs.readdirSync(profilesDir, { withFileTypes: true })
      .filter((e) => e.isFile() && /\.json$/i.test(e.name))
      .map((e) => e.name.replace(/\.json$/i, ''))
      .filter((id) => SAFE_ID.test(id) && id !== '.' && id !== '..')
      .sort()
    if (profileIds.length === 0) throw new Error('fixture must stage at least one valid profile JSON under SPT_Runtime/user/profiles')
    const databaseDir = path.join(runtimeDir, 'SPT_Data', 'database')
    if (!fs.existsSync(databaseDir) || !fs.statSync(databaseDir).isDirectory()) throw new Error('fixture must stage SPT_Runtime/SPT_Data/database (real pages need game database data)')
    if (fs.readdirSync(databaseDir).length === 0) throw new Error('fixture SPT_Data/database is empty; stage the isolated database files needed by the pages under test')
    if (plan.config.currentProfile && !profileIds.includes(plan.config.currentProfile)) throw new Error(`fixture currentProfile ${plan.config.currentProfile} is not among staged profiles: ${profileIds.join(', ')}`)

    const serverId = serverIdForPath(runtimeDir)
    const config = {
      servers: [{ id: serverId, path: runtimeDir }],
      currentServerId: serverId,
      splashSeen: plan.config.splashSeen,
      onboarded: plan.config.onboarded
    }
    const seedFile = (file, value) => { writeNewJson(file, value); writtenAppFiles.push(file) }
    seedFile(path.join(APP_DATA_DIR, 'config.json'), config)
    if (plan.config.currentProfile) seedFile(path.join(APP_DATA_DIR, 'state.json'), { current: { [serverId]: plan.config.currentProfile } })
    if (plan.settings !== null) seedFile(path.join(APP_DATA_DIR, 'settings.json'), plan.settings)

    const sortedFiles = [...state.files].sort((a, b) => (a.path < b.path ? -1 : a.path > b.path ? 1 : 0))
    const treeSha256 = sha256(sortedFiles.map((f) => `${f.sha256} ${f.bytes} ${f.path}\n`).join(''))
    const summary = {
      schema: 'phx.quiet-fixture-staged.v1', name: plan.name, manifest: plan.manifestReal, sourceRoot: plan.sourceRoot,
      semanticsRoot: SEMANTICS_ROOT, runtimeDir, serverId,
      config, seededStateProfile: plan.config.currentProfile, settingsSeeded: plan.settings !== null,
      markerCreated, profileIds, copyCount: state.files.filter((f) => !f.synthetic).length, directoriesCreated: state.directories,
      bytes: state.bytes, treeSha256,
      sourcePolicy: 'Explicit isolated copy read-only; runner only writes dedicated appdata. Real SPT/profile paths are never discovered or modified.'
    }
    return { summary, files: sortedFiles, filesJsonl: sortedFiles.map((f) => JSON.stringify(f)).join('\n') + '\n' }
  } catch (err) {
    for (const file of writtenAppFiles) { try { fs.unlinkSync(file) } catch { /* best effort for this run's just-created seed file */ } }
    try { fs.rmSync(SEMANTICS_ROOT, { recursive: true, force: true }) } catch { /* original error is primary; next --fresh-data clears leftovers */ }
    throw err
  }
}
