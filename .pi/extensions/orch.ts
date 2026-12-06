// managed-by: orch init --tools pi
// managed-version: 1
// Do not edit by hand: 'orch init --tools pi' rewrites this file.
// Remove it with 'orch init --tools none'.

import { spawnSync } from "node:child_process";
import { randomUUID } from "node:crypto";
import { writeFileSync } from "node:fs";

/** Parameters and results are plain JSON so no schema package is required. */
type JsonObject = Record<string, unknown>;

type Environment = Record<string, string | undefined>;

interface CliSpec {
  command: string;
  prefixArgs: string[];
}

interface CliResult {
  command: string;
  args: string[];
  stdout: string;
  stderr: string;
  exitCode: number;
}

/**
 * The subset of the host SessionManager this extension reads and creates. The
 * class is taken from the live instance on the context, so no external package
 * is imported; when the statics are missing the extension stops instead of
 * faking a switch.
 */
interface SessionManagerView {
  getSessionFile?(): string | undefined;
  getSessionId?(): string;
  getCwd?(): string;
  getLeafId?(): string | null;
  getBranch?(fromId?: string): unknown[];
  getHeader?(): unknown;
}

interface SessionManagerClass {
  create(cwd: string, sessionDir?: string, options?: JsonObject): SessionManagerView;
  open(path: string, sessionDir?: string, cwdOverride?: string): SessionManagerView;
}

interface ToolContext {
  cwd?: string;
  ui?: {
    notify?(message: string, level?: string): void;
    confirm?(title: string, message: string): Promise<boolean> | boolean;
  };
  sessionManager?: SessionManagerView;
  switchSession?(
    sessionPath: string,
    options?: { withSession?: (context: ToolContext) => Promise<void> | void },
  ): Promise<{ cancelled?: boolean }> | { cancelled?: boolean };
  waitForIdle?(): Promise<void>;
  isIdle?(): boolean;
  sendMessage?(message: JsonObject): Promise<void> | void;
}

interface ToolResult {
  content: Array<{ type: "text"; text: string }>;
  details: JsonObject;
  terminate?: boolean;
}

interface ToolDefinition {
  name: string;
  label: string;
  description: string;
  executionMode?: "parallel" | "sequential";
  exposure?: "direct" | "model-only" | "hidden";
  parameters: JsonObject;
  execute(
    toolCallId: string,
    params: JsonObject,
    signal: unknown,
    onUpdate: unknown,
    context: ToolContext,
  ): Promise<ToolResult> | ToolResult;
}

interface PiCommandDefinition {
  description: string;
  handler(args: string, context: ToolContext): Promise<void> | void;
}

interface PiExtensionApi {
  registerTool?(tool: ToolDefinition): void;
  registerCommand?(name: string, command: PiCommandDefinition): void;
  sendUserMessage?(content: string, options?: { expandPromptTemplates?: boolean }): void;
  on?(event: string, handler: (event: unknown, context: unknown) => unknown): void;
}

/**
 * Raised for every CLI failure. The original exit code, command and stderr are
 * kept so a tool can surface the real error instead of a generic message; the
 * extension never falls back to a default answer.
 */
export class CliError extends Error {
  readonly command: string;
  readonly args: string[];
  readonly code: string;
  readonly exitCode: number | null;

  constructor(
    command: string,
    args: string[],
    code: string,
    exitCode: number | null,
    detail: string,
  ) {
    super(command + " " + args.join(" ") + " failed (" + code + "): " + detail);
    this.name = "CliError";
    this.command = command;
    this.args = args;
    this.code = code;
    this.exitCode = exitCode;
  }
}

function resolveCli(
  env: Environment,
  binVariable: string,
  argsVariable: string,
  fallback: string,
): CliSpec {
  const command = (env[binVariable] || "").trim() || fallback;
  const rawArgs = (env[argsVariable] || "").trim();
  let prefixArgs: string[] = [];
  if (rawArgs.length > 0) {
    let parsed: unknown;
    try {
      parsed = JSON.parse(rawArgs);
    } catch (error) {
      throw new Error(
        argsVariable +
          " must be a JSON array of strings: " +
          (error instanceof Error ? error.message : String(error)),
      );
    }
    if (!Array.isArray(parsed) || parsed.some((item) => typeof item !== "string")) {
      throw new Error(argsVariable + " must be a JSON array of strings.");
    }
    prefixArgs = parsed as string[];
  }
  return { command, prefixArgs };
}

function runCli(spec: CliSpec, args: string[], cwd: string, env: Environment): CliResult {
  const child = spawnSync(spec.command, spec.prefixArgs.concat(args), {
    cwd,
    env,
    encoding: "utf8",
    maxBuffer: 16 * 1024 * 1024,
  });
  if (child.error) {
    throw new CliError(spec.command, args, "spawn_failed", null, child.error.message);
  }
  return {
    command: spec.command,
    args,
    stdout: child.stdout || "",
    stderr: child.stderr || "",
    exitCode: child.status === null ? 1 : child.status,
  };
}

function runChecked(spec: CliSpec, args: string[], cwd: string, env: Environment): CliResult {
  const result = runCli(spec, args, cwd, env);
  if (result.exitCode !== 0) {
    const detail = (result.stderr || result.stdout).trim();
    throw new CliError(
      spec.command,
      args,
      "exit_" + result.exitCode,
      result.exitCode,
      detail.length > 0 ? detail : "no output",
    );
  }
  return result;
}

function parseCliJson<T>(result: CliResult): T {
  try {
    return JSON.parse(result.stdout) as T;
  } catch (error) {
    throw new CliError(
      result.command,
      result.args,
      "invalid_json",
      null,
      error instanceof Error ? error.message : String(error),
    );
  }
}

function runOrch(args: string[], cwd: string, env?: Environment): CliResult {
  const resolved = env || process.env;
  return runChecked(
    resolveCli(resolved, "ORCH_BIN", "ORCH_CLI_ARGS", "orch"),
    args,
    cwd,
    resolved,
  );
}

function runOrchJson<T>(args: string[], cwd: string, env?: Environment): T {
  return parseCliJson<T>(runOrch(args, cwd, env));
}

function runOpenSpecJson<T>(args: string[], cwd: string, env?: Environment): T {
  const resolved = env || process.env;
  return parseCliJson<T>(
    runChecked(
      resolveCli(resolved, "OPENSPEC_BIN", "OPENSPEC_CLI_ARGS", "openspec"),
      args,
      cwd,
      resolved,
    ),
  );
}

function requireString(input: JsonObject, key: string, tool: string): string {
  const value = input[key];
  if (typeof value !== "string" || value.trim().length === 0) {
    throw new Error(tool + " requires a non-empty '" + key + "' argument.");
  }
  return value.trim();
}

function formatResult(value: unknown): string {
  return JSON.stringify(value, null, 2);
}

function textResult(text: string, details?: JsonObject): ToolResult {
  return { content: [{ type: "text", text }], details: details || {} };
}

/**
 * Later sections append one setup callback each, in file order. The default
 * export below runs at load time, after the whole module has been evaluated,
 * so every section is registered no matter where it sits in the file.
 */
const PI_ORCH_SETUP: Array<(pi: PiExtensionApi) => void> = [];

function registerTools(pi: PiExtensionApi, tools: readonly ToolDefinition[]): void {
  if (typeof pi.registerTool !== "function") {
    throw new Error(
      "The running Pi version does not expose registerTool; update Pi before using the orch extension.",
    );
  }
  for (const tool of tools) {
    pi.registerTool(tool);
  }
}

export default function registerOrchExtension(pi: PiExtensionApi): void {
  for (const setup of PI_ORCH_SETUP) {
    setup(pi);
  }
}

// ---------------------------------------------------------------------------
// Worktree and workspace tools
// ---------------------------------------------------------------------------

function toolCwd(input: JsonObject, context: ToolContext): string {
  const override = optionalStringValue(input, "cwd");
  if (override !== undefined) {
    return override;
  }
  return typeof context.cwd === "string" && context.cwd.length > 0
    ? context.cwd
    : process.cwd();
}

function optionalStringValue(input: JsonObject, key: string): string | undefined {
  const value = input[key];
  if (value === undefined || value === null) {
    return undefined;
  }
  if (typeof value !== "string") {
    throw new Error("'" + key + "' must be a string when provided.");
  }
  const trimmed = value.trim();
  return trimmed.length > 0 ? trimmed : undefined;
}

function optionalNumberValue(input: JsonObject, key: string): number | undefined {
  const value = input[key];
  if (value === undefined || value === null) {
    return undefined;
  }
  if (typeof value !== "number" || !Number.isFinite(value)) {
    throw new Error("'" + key + "' must be a finite number when provided.");
  }
  return value;
}

function optionalBooleanValue(input: JsonObject, key: string): boolean {
  const value = input[key];
  if (value === undefined || value === null) {
    return false;
  }
  if (typeof value !== "boolean") {
    throw new Error("'" + key + "' must be a boolean when provided.");
  }
  return value;
}

function optionalStringList(input: JsonObject, key: string): string[] | undefined {
  const value = input[key];
  if (value === undefined || value === null) {
    return undefined;
  }
  if (!Array.isArray(value) || value.some((item) => typeof item !== "string")) {
    throw new Error("'" + key + "' must be an array of strings when provided.");
  }
  const list = (value as string[])
    .map((item) => item.trim())
    .filter((item) => item.length > 0);
  return list.length > 0 ? list : undefined;
}

function pushFlag(args: string[], flag: string, enabled: boolean): void {
  if (enabled) {
    args.push(flag);
  }
}

function pushValue(args: string[], flag: string, value: string | undefined): void {
  if (value !== undefined) {
    args.push(flag, value);
  }
}

/** Runs one orch workspace subcommand and parses its single JSON document. */
function runWorkspaceJson<T>(args: string[], cwd: string): T {
  return runOrchJson<T>(["workspace"].concat(args, ["--json"]), cwd);
}

function asObject(value: unknown): JsonObject {
  return value !== null && typeof value === "object" && !Array.isArray(value)
    ? (value as JsonObject)
    : {};
}

function asObjectArray(value: unknown): JsonObject[] {
  if (!Array.isArray(value)) {
    return [];
  }
  return value.filter(
    (item) => item !== null && typeof item === "object" && !Array.isArray(item),
  ) as JsonObject[];
}

function stringField(source: JsonObject, key: string): string | undefined {
  const value = source[key];
  return typeof value === "string" && value.trim().length > 0
    ? value.trim()
    : undefined;
}

function normalizePath(value: string): string {
  const normalized = value.replace(/\\/g, "/").replace(/\/+$/, "");
  return process.platform === "win32" ? normalized.toLowerCase() : normalized;
}

function samePath(left: string, right: string): boolean {
  return normalizePath(left) === normalizePath(right);
}

function firstArray(source: JsonObject, keys: string[]): JsonObject[] {
  for (const key of keys) {
    if (Array.isArray(source[key])) {
      return asObjectArray(source[key]);
    }
  }
  return [];
}

/**
 * Payload of one 'orch workspace --json' envelope. Every subcommand answers
 * with {schema_version, ok, operation, outcome, detail}, and detail names the
 * subcommand while carrying its fields (detail.worktrees, detail.leases,
 * detail.same, detail.state...). A payload-only document is still accepted so
 * neither shape silently degrades into an empty answer.
 */
function workspaceDetail(envelope: JsonObject): JsonObject {
  const detail = asObject(envelope["detail"]);
  return Object.keys(detail).length > 0 ? detail : envelope;
}

/** stringField from the envelope detail first, then from the envelope itself. */
function detailField(envelope: JsonObject, key: string): string | undefined {
  return (
    stringField(workspaceDetail(envelope), key) ?? stringField(envelope, key)
  );
}

/** firstArray from the envelope detail first, then from the envelope itself. */
function detailArray(envelope: JsonObject, keys: string[]): JsonObject[] {
  const inside = firstArray(workspaceDetail(envelope), keys);
  return inside.length > 0 ? inside : firstArray(envelope, keys);
}

const DEFAULT_PROTECTED_BRANCHES = ["main", "master", "trunk"];

function protectedBranchNames(list: JsonObject): string[] {
  const value =
    workspaceDetail(list)["protected_branches"] ?? list["protected_branches"];
  if (Array.isArray(value)) {
    const names = value.filter(
      (item): item is string => typeof item === "string" && item.trim().length > 0,
    );
    if (names.length > 0) {
      return names;
    }
  }
  return DEFAULT_PROTECTED_BRANCHES;
}

function findCurrentWorktree(
  worktrees: JsonObject[],
  cwd: string,
): JsonObject | undefined {
  for (const entry of worktrees) {
    const path = stringField(entry, "path");
    if (path !== undefined && samePath(path, cwd)) {
      return entry;
    }
  }
  return undefined;
}

function addCommandFor(change: string | undefined, task: string | undefined): string {
  const parts = ["orch workspace add", "--change", change ?? "<change>"];
  if (task !== undefined) {
    parts.push("--task", task);
  }
  return parts.join(" ");
}

/**
 * Read-only gate answering two questions before a new change is written:
 * is this directory an isolated worktree, and does an active write lease
 * already claim it? Both answers come from orch workspace; the extension
 * only projects the CLI payload and never re-derives lease state itself.
 */
function buildPreflightReport(
  cwd: string,
  intent: string,
  change: string | undefined,
  task: string | undefined,
  listPayload: JsonObject,
  leasePayload: JsonObject,
): JsonObject {
  const worktrees = detailArray(listPayload, ["worktrees", "items"]);
  const leases = detailArray(leasePayload, ["leases", "items"]);
  const current = findCurrentWorktree(worktrees, cwd);
  const branch = current !== undefined
    ? stringField(current, "branch")
    : detailField(listPayload, "branch");
  const protectedBranches = protectedBranchNames(listPayload);
  const protectedBranch = branch !== undefined && protectedBranches.indexOf(branch) >= 0;
  const mainPath =
    detailField(listPayload, "main_worktree") ??
    detailField(listPayload, "repo_root");
  const primary =
    current === undefined
      ? false
      : current["primary"] === true ||
        current["main"] === true ||
        (mainPath !== undefined && (() => {
          const path = stringField(current, "path");
          return path !== undefined && samePath(path, mainPath);
        })());
  const isolated = current !== undefined && !primary && !protectedBranch;

  const writeLeases = leases.filter((lease) => {
    if (stringField(lease, "mode") !== "write" || lease["stale"] === true) {
      return false;
    }
    const worktree = stringField(lease, "worktree") ?? stringField(lease, "path");
    return worktree === undefined || samePath(worktree, cwd);
  });
  const leaseConflict = writeLeases.length > 0;
  const safe = !protectedBranch && !leaseConflict;
  const addCommand = addCommandFor(change, task);

  const guidance: string[] = [];
  if (current === undefined) {
    guidance.push(
      "This directory is not a registered worktree of the current repository; register it or create an isolated one with: " +
        addCommand +
        ".",
    );
  } else if (primary) {
    guidance.push(
      "This is the primary checkout. Create an isolated worktree before writing: " + addCommand + ".",
    );
  } else if (protectedBranch) {
    guidance.push(
      "Branch '" +
        (branch ?? "unknown") +
        "' is protected. Create an isolated worktree before writing: " +
        addCommand +
        ".",
    );
  }
  if (leaseConflict) {
    const holders = writeLeases
      .map((lease) => stringField(lease, "session_id") ?? stringField(lease, "session") ?? "unknown")
      .join(", ");
    guidance.push(
      "An active write lease claims this worktree (holder: " +
        holders +
        "). Wait for it to be released or switch to another worktree.",
    );
  }
  if (safe && isolated) {
    guidance.push(
      "Workspace is isolated and no active write lease claims it; a new change can be started here.",
    );
  }

  return {
    cwd,
    intent,
    change: change ?? null,
    task: task ?? null,
    branch: branch ?? null,
    bound_change: current !== undefined ? stringField(current, "change") ?? null : null,
    worktree: current !== undefined ? stringField(current, "path") ?? null : null,
    isolation: isolated ? "isolated" : primary ? "primary" : "unregistered",
    isolated,
    protected_branch: protectedBranch,
    protected_branches: protectedBranches,
    write_leases: writeLeases.map((lease) => ({
      session_id: stringField(lease, "session_id") ?? stringField(lease, "session") ?? null,
      mode: stringField(lease, "mode") ?? null,
      worktree: stringField(lease, "worktree") ?? stringField(lease, "path") ?? null,
      task: stringField(lease, "task") ?? null,
      expires_at: stringField(lease, "expires_at") ?? null,
    })),
    lease_conflict: leaseConflict,
    safe_for_new_change: safe && isolated,
    recommended_action: safe && isolated ? "proceed" : "create_worktree",
    add_command: addCommand,
    guidance,
    sources: {
      worktrees: "orch workspace list --json",
      leases: "orch workspace lease list --json",
    },
    worktree_count: worktrees.length,
  };
}

const WORKTREE_TOOLS: ToolDefinition[] = [
  {
    name: "worktree_list",
    label: "Worktree List",
    description:
      "List the worktrees registered for this repository through the orch CLI, including branch, bound change and occupancy.",
    parameters: {
      type: "object",
      additionalProperties: false,
      properties: {
        detailed: {
          type: "boolean",
          description: "Ask for full paths, HEAD commits and diagnostics (--detailed).",
        },
        cwd: { type: "string", description: "Optional working directory override." },
      },
    },
    async execute(_toolCallId, params, _signal, _onUpdate, context) {
      const cwd = toolCwd(params, context);
      const args: string[] = ["list"];
      pushFlag(args, "--detailed", optionalBooleanValue(params, "detailed"));
      const payload = runWorkspaceJson<JsonObject>(args, cwd);
      return textResult(formatResult(payload), { payload });
    },
  },
  {
    name: "worktree_add",
    label: "Worktree Add",
    description:
      "Create or reuse the managed worktree for a change/task, or a named task worktree outside the primary checkout, through the orch CLI. The CLI derives and validates the location.",
    parameters: {
      type: "object",
      additionalProperties: false,
      properties: {
        name: {
          type: "string",
          description:
            "Kebab-case task name for a standalone worktree (--name), for example fix-login-race.",
        },
        branch: {
          type: "string",
          description: "Existing or requested branch name (--branch) instead of name/change.",
        },
        change: { type: "string", description: "OpenSpec change ID (--change)." },
        task: { type: "string", description: "Optional task position inside the change (--task)." },
        path: { type: "string", description: "Optional target path override (--path)." },
        root: {
          type: "string",
          description:
            "Optional root for managed worktrees (--root). The CLI still refuses paths inside the primary repository.",
        },
        startPoint: { type: "string", description: "Optional git start ref (--start-point)." },
        preview: {
          type: "boolean",
          description: "Report the plan without creating anything (--preview).",
        },
        confirm: {
          type: "boolean",
          description: "Explicit confirmation to create the worktree (--yes).",
        },
        verifyChange: {
          type: "boolean",
          description:
            "Confirm through the openspec CLI that the change exists before creating the worktree.",
        },
        cwd: { type: "string", description: "Optional working directory override." },
      },
    },
    async execute(_toolCallId, params, _signal, _onUpdate, context) {
      const cwd = toolCwd(params, context);
      const name = optionalStringValue(params, "name");
      const branch = optionalStringValue(params, "branch");
      const change = optionalStringValue(params, "change");
      if (name === undefined && branch === undefined && change === undefined) {
        throw new Error(
          "worktree_add requires one of 'name' (kebab-case), 'branch' or 'change'.",
        );
      }
      if (name !== undefined && !/^[a-z0-9]+(?:-[a-z0-9]+)*$/.test(name)) {
        throw new Error(
          "worktree_add 'name' must be kebab-case (lowercase letters, digits and single dashes): '" +
            name +
            "'.",
        );
      }
      if (optionalBooleanValue(params, "verifyChange")) {
        if (change === undefined) {
          throw new Error("worktree_add verifyChange requires a 'change' argument.");
        }
        runOpenSpecJson<JsonObject>(["show", change, "--no-interactive", "--json"], cwd);
      }
      const args: string[] = ["add"];
      pushValue(args, "--name", name);
      pushValue(args, "--branch", branch);
      pushValue(args, "--change", change);
      pushValue(args, "--task", optionalStringValue(params, "task"));
      pushValue(args, "--path", optionalStringValue(params, "path"));
      pushValue(args, "--root", optionalStringValue(params, "root"));
      pushValue(args, "--start-point", optionalStringValue(params, "startPoint"));
      pushFlag(args, "--preview", optionalBooleanValue(params, "preview"));
      pushFlag(args, "--yes", optionalBooleanValue(params, "confirm"));
      const payload = runWorkspaceJson<JsonObject>(args, cwd);
      return textResult(formatResult(payload), { payload });
    },
  },
  {
    name: "worktree_remove",
    label: "Worktree Remove (delete)",
    description:
      "Remove (delete) one managed worktree after the CLI preflight. Use preview: true to inspect blockers; forcing removal requires confirm: true.",
    parameters: {
      type: "object",
      additionalProperties: false,
      required: ["target"],
      properties: {
        target: { type: "string", description: "Exact branch name or absolute worktree path." },
        keepBranch: { type: "boolean", description: "Keep the task branch after removal (--keep-branch)." },
        preview: {
          type: "boolean",
          description: "Report the removal checks without deleting anything (--preview).",
        },
        force: { type: "boolean", description: "Force removal after blockers (--force); needs confirm." },
        confirm: { type: "boolean", description: "Explicit confirmation to remove the worktree (--yes)." },
        cwd: { type: "string", description: "Optional working directory override." },
      },
    },
    async execute(_toolCallId, params, _signal, _onUpdate, context) {
      const cwd = toolCwd(params, context);
      const target = requireString(params, "target", "worktree_remove");
      const force = optionalBooleanValue(params, "force");
      const confirm = optionalBooleanValue(params, "confirm");
      if (force && !confirm) {
        throw new Error(
          "worktree_remove requires confirm: true before forcing removal of " + target + ".",
        );
      }
      const args: string[] = ["remove", target];
      pushFlag(args, "--keep-branch", optionalBooleanValue(params, "keepBranch"));
      pushFlag(args, "--preview", optionalBooleanValue(params, "preview"));
      pushFlag(args, "--yes", confirm);
      pushFlag(args, "--force", force);
      const payload = runWorkspaceJson<JsonObject>(args, cwd);
      return textResult(formatResult(payload), { payload });
    },
  },
  {
    name: "worktree_remove_batch",
    label: "Worktree Remove Batch",
    description:
      "Remove several managed worktrees in one preflight-guarded batch. Forcing removal requires confirm: true.",
    parameters: {
      type: "object",
      additionalProperties: false,
      required: ["targets"],
      properties: {
        targets: {
          type: "array",
          items: { type: "string" },
          description: "Two or more exact branch names or absolute worktree paths.",
        },
        reason: { type: "string", description: "Single-line cleanup reason (--reason)." },
        keepBranch: { type: "boolean", description: "Keep the task branches after removal (--keep-branch)." },
        preview: {
          type: "boolean",
          description: "Report the batch checks without deleting anything (--preview).",
        },
        force: { type: "boolean", description: "Force removal after blockers (--force); needs confirm." },
        confirm: { type: "boolean", description: "Explicit confirmation for a forced batch removal (--yes)." },
        cwd: { type: "string", description: "Optional working directory override." },
      },
    },
    async execute(_toolCallId, params, _signal, _onUpdate, context) {
      const cwd = toolCwd(params, context);
      const targets = optionalStringList(params, "targets") ?? [];
      if (targets.length < 2) {
        throw new Error("worktree_remove_batch requires at least two entries in 'targets'.");
      }
      const force = optionalBooleanValue(params, "force");
      const confirm = optionalBooleanValue(params, "confirm");
      if (force && !confirm) {
        throw new Error(
          "worktree_remove_batch requires confirm: true before forcing a batch removal.",
        );
      }
      const args: string[] = ["remove-batch"].concat(targets);
      pushValue(args, "--reason", optionalStringValue(params, "reason"));
      pushFlag(args, "--keep-branch", optionalBooleanValue(params, "keepBranch"));
      pushFlag(args, "--preview", optionalBooleanValue(params, "preview"));
      pushFlag(args, "--yes", confirm);
      pushFlag(args, "--force", force);
      const payload = runWorkspaceJson<JsonObject>(args, cwd);
      return textResult(formatResult(payload), { payload });
    },
  },
  {
    name: "worktree_pairing_check",
    label: "Worktree Pairing Check",
    description:
      "Read-only view of each worktree's remote pairing and disposition state. Probing is delegated to the orch CLI; no connection is opened here.",
    parameters: {
      type: "object",
      additionalProperties: false,
      properties: {
        target: { type: "string", description: "Optional branch, path or change to select one entry." },
        all: { type: "boolean", description: "Report every registered worktree even when target is set." },
        probe: { type: "boolean", description: "Ask the CLI to probe declared remotes (--probe)." },
        detailed: { type: "boolean", description: "Ask for full paths and diagnostics (--detailed)." },
        cwd: { type: "string", description: "Optional working directory override." },
      },
    },
    async execute(_toolCallId, params, _signal, _onUpdate, context) {
      const cwd = toolCwd(params, context);
      const target = optionalStringValue(params, "target");
      const args: string[] = ["list"];
      pushFlag(args, "--detailed", optionalBooleanValue(params, "detailed"));
      pushFlag(args, "--probe", optionalBooleanValue(params, "probe"));
      const payload = runWorkspaceJson<JsonObject>(args, cwd);
      const detail = workspaceDetail(payload);
      const keepAll = optionalBooleanValue(params, "all") || target === undefined;
      const entries = detailArray(payload, ["worktrees", "items"])
        .filter((entry) => {
          if (keepAll || target === undefined) {
            return true;
          }
          const path = stringField(entry, "path");
          const branch = stringField(entry, "branch");
          const change = stringField(entry, "change");
          return (
            (path !== undefined && (samePath(path, target) || path.indexOf(target) >= 0)) ||
            branch === target ||
            change === target
          );
        })
        .map((entry) => ({
          path: stringField(entry, "path") ?? null,
          branch: stringField(entry, "branch") ?? null,
          change: stringField(entry, "change") ?? null,
          state: stringField(entry, "state") ?? null,
          registered: entry["registered"] === true,
          primary: entry["primary"] === true,
          current: entry["current"] === true,
          remotes: entry["remotes"] ?? [],
          pairing: entry["pairing"] ?? null,
        }));
      const report = {
        source: "orch workspace list --json",
        probe: optionalBooleanValue(params, "probe"),
        target: target ?? null,
        pairing: detail["pairing"] ?? null,
        count: entries.length,
        entries,
      };
      const details: JsonObject = {
        source: report.source,
        probe: report.probe,
        target: report.target,
        pairing: report.pairing,
        count: report.count,
        entries: report.entries,
      };
      return textResult(formatResult(report), details);
    },
  },
  {
    name: "worktree_lease",
    label: "Worktree Lease",
    description:
      "Acquire, heartbeat, release, list or prune session leases through the orch CLI. Write leases are single-writer guarded by the CLI.",
    parameters: {
      type: "object",
      additionalProperties: false,
      required: ["action"],
      properties: {
        action: {
          type: "string",
          enum: ["acquire", "heartbeat", "release", "list", "prune"],
          description: "Lease action (orch workspace lease <action>).",
        },
        session: { type: "string", description: "Session identifier (--session)." },
        mode: {
          type: "string",
          enum: ["read", "write"],
          description: "Lease mode for acquire (--mode).",
        },
        worktree: { type: "string", description: "Bound worktree branch or path (--worktree)." },
        change: { type: "string", description: "Bound change (--change)." },
        task: { type: "string", description: "Bound task position (--task)." },
        ttl: { type: "number", description: "Lease lifetime in seconds (--ttl)." },
        cwd: { type: "string", description: "Optional working directory override." },
      },
    },
    async execute(_toolCallId, params, _signal, _onUpdate, context) {
      const cwd = toolCwd(params, context);
      const action = requireString(params, "action", "worktree_lease");
      const allowed = ["acquire", "heartbeat", "release", "list", "prune"];
      if (allowed.indexOf(action) < 0) {
        throw new Error(
          "worktree_lease action must be one of " + allowed.join(", ") + "; got '" + action + "'.",
        );
      }
      const args: string[] = ["lease", action];
      pushValue(args, "--session", optionalStringValue(params, "session"));
      pushValue(args, "--mode", optionalStringValue(params, "mode"));
      pushValue(args, "--worktree", optionalStringValue(params, "worktree"));
      pushValue(args, "--change", optionalStringValue(params, "change"));
      pushValue(args, "--task", optionalStringValue(params, "task"));
      const ttl = optionalNumberValue(params, "ttl");
      if (ttl !== undefined) {
        args.push("--ttl", String(ttl));
      }
      const payload = runWorkspaceJson<JsonObject>(args, cwd);
      return textResult(formatResult(payload), { payload });
    },
  },
  {
    name: "worktree_agents",
    label: "Worktree Agents",
    description:
      "Observe visible assistants and occupancy for this and neighbouring worktrees through the orch CLI. Unknown or partial observation is reported as such.",
    parameters: {
      type: "object",
      additionalProperties: false,
      properties: {
        brief: { type: "boolean", description: "Request the single-line summary (--brief)." },
        selfAddress: { type: "string", description: "Optional caller terminal/session address (--self-address)." },
        cwd: { type: "string", description: "Optional working directory override." },
      },
    },
    async execute(_toolCallId, params, _signal, _onUpdate, context) {
      const cwd = toolCwd(params, context);
      const brief = optionalBooleanValue(params, "brief");
      const args: string[] = ["agents"];
      pushFlag(args, "--brief", brief);
      pushValue(args, "--self-address", optionalStringValue(params, "selfAddress"));
      if (brief) {
        const result = runOrch(["workspace"].concat(args), cwd);
        const summary = result.stdout.trim();
        return textResult(summary, { summary });
      }
      const payload = runWorkspaceJson<JsonObject>(args, cwd);
      return textResult(formatResult(payload), { payload });
    },
  },
  {
    name: "worktree_closeout",
    label: "Worktree Closeout",
    description:
      "Run the closeout checks (merged, clean, unoccupied, remotes handled) through the orch CLI. The CLI refuses destructive steps until every check passes.",
    parameters: {
      type: "object",
      additionalProperties: false,
      required: ["target"],
      properties: {
        target: { type: "string", description: "Exact branch name or absolute worktree path." },
        dryRun: { type: "boolean", description: "Report the checks without removing anything (--dry-run)." },
        keepBranch: { type: "boolean", description: "Keep the task branch after removal (--keep-branch)." },
        retainRemote: {
          type: "boolean",
          description: "Explicitly accept keeping the remote checkout (--retain-remote).",
        },
        cwd: { type: "string", description: "Optional working directory override." },
      },
    },
    async execute(_toolCallId, params, _signal, _onUpdate, context) {
      const cwd = toolCwd(params, context);
      const target = requireString(params, "target", "worktree_closeout");
      const args: string[] = ["closeout", target];
      pushFlag(args, "--dry-run", optionalBooleanValue(params, "dryRun"));
      pushFlag(args, "--keep-branch", optionalBooleanValue(params, "keepBranch"));
      pushFlag(args, "--retain-remote", optionalBooleanValue(params, "retainRemote"));
      const payload = runWorkspaceJson<JsonObject>(args, cwd);
      return textResult(formatResult(payload), { payload });
    },
  },
  {
    name: "workspace_preflight",
    label: "Workspace Preflight",
    description:
      "Read-only gate before writing a new change: reports whether this directory is an isolated worktree and whether an active write lease claims it, then gives the exact command to create an isolated worktree.",
    parameters: {
      type: "object",
      additionalProperties: false,
      properties: {
        intent: {
          type: "string",
          enum: ["continuing", "independent"],
          description: "Whether the caller continues an existing effort or starts an independent one.",
        },
        change: { type: "string", description: "Change ID the caller intends to work on." },
        task: { type: "string", description: "Optional task position inside that change." },
        cwd: { type: "string", description: "Optional working directory override." },
      },
    },
    async execute(_toolCallId, params, _signal, _onUpdate, context) {
      const cwd = toolCwd(params, context);
      const intent = optionalStringValue(params, "intent") ?? "independent";
      if (intent !== "continuing" && intent !== "independent") {
        throw new Error("workspace_preflight intent must be 'continuing' or 'independent'.");
      }
      const change = optionalStringValue(params, "change");
      const task = optionalStringValue(params, "task");
      const listPayload = runWorkspaceJson<JsonObject>(["list"], cwd);
      const leasePayload = runWorkspaceJson<JsonObject>(["lease", "list"], cwd);
      const report = buildPreflightReport(cwd, intent, change, task, listPayload, leasePayload);
      return textResult(formatResult(report), report);
    },
  },
];

PI_ORCH_SETUP.push((pi) => registerTools(pi, WORKTREE_TOOLS));

// ---------------------------------------------------------------------------
// Session switch, /worktree commands and the bare git worktree shell gate
// ---------------------------------------------------------------------------

interface SwitchTarget {
  path: string;
  branch: string | null;
  head: string | null;
  change: string | null;
}

interface PendingWorktreeSwitch {
  nonce: string;
  selector: string;
  target: SwitchTarget;
  sessionId?: string;
  generation: number;
}

interface SwitchState {
  pending?: PendingWorktreeSwitch;
  dispatching: boolean;
  generation: number;
}

const switchState: SwitchState = { dispatching: false, generation: 0 };

/**
 * True only when the host let this extension register a command, listen to
 * events and send a user message. Without all three the switch cannot be
 * dispatched after the tool reply, and the tool refuses instead of degrading.
 */
let switchDispatchSupported = false;

const WORKTREE_COMMAND_SUBCOMMANDS = [
  "list",
  "add",
  "remove",
  "remove-batch",
  "switch",
  "lease",
  "agents",
  "closeout",
  "guard-hook",
];

const WORKTREE_COMMAND_USAGE = [
  "/worktree forwards its arguments to 'orch workspace' (default: list).",
  "Subcommands: " + WORKTREE_COMMAND_SUBCOMMANDS.join(", ") + ".",
  "Examples: /worktree list --detailed | /worktree switch orch/<change>/<task> | /worktree-add --change <change> --task <task>",
].join("\n");

function resetSwitchState(): void {
  switchState.generation += 1;
  switchState.pending = undefined;
  switchState.dispatching = false;
}

function commandCwd(context: ToolContext | undefined): string {
  const cwd = context === undefined ? undefined : context.cwd;
  return typeof cwd === "string" && cwd.length > 0 ? cwd : process.cwd();
}

/** Splits a slash-command argument string into words, honouring quotes. */
function splitCommandArgs(raw: string): string[] {
  const tokens: string[] = [];
  let current = "";
  let quote: string | null = null;
  let pending = false;
  for (const character of raw) {
    if (quote !== null) {
      if (character === quote) {
        quote = null;
      } else {
        current += character;
      }
      pending = true;
      continue;
    }
    if (character === '"' || character === "'") {
      quote = character;
      pending = true;
      continue;
    }
    if (
      character === " " ||
      character === "\t" ||
      character === "\r" ||
      character === "\n"
    ) {
      if (pending) {
        tokens.push(current);
        current = "";
        pending = false;
      }
      continue;
    }
    current += character;
    pending = true;
  }
  if (pending) {
    tokens.push(current);
  }
  return tokens;
}

function errorMessage(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

function worktreeEntries(payload: JsonObject): JsonObject[] {
  return detailArray(payload, ["worktrees", "items"]);
}

function toSwitchTarget(entry: JsonObject): SwitchTarget {
  const path = stringField(entry, "path");
  if (path === undefined) {
    throw new Error(
      "An 'orch workspace list --json' entry has no path; inspect the payload with 'orch workspace list --json' before switching.",
    );
  }
  return {
    path,
    branch: stringField(entry, "branch") ?? null,
    head: stringField(entry, "head") ?? stringField(entry, "commit") ?? null,
    change: stringField(entry, "change") ?? null,
  };
}

/**
 * Resolves a selector against the registered worktrees of the current
 * repository. Only exact registrations count: no fuzzy match can send the
 * session into an unregistered directory.
 */
function selectRegisteredTarget(selector: string, cwd: string): SwitchTarget {
  const entries = worktreeEntries(runWorkspaceJson<JsonObject>(["list"], cwd));
  const matches = entries.filter((entry) => {
    const path = stringField(entry, "path");
    const branch = stringField(entry, "branch");
    return (
      (path !== undefined && (samePath(path, selector) || path === selector)) ||
      (branch !== undefined && branch === selector)
    );
  });
  if (matches.length === 0) {
    const known = entries
      .map((entry) => stringField(entry, "branch") ?? stringField(entry, "path") ?? "unknown")
      .join(", ");
    throw new Error(
      "No registered worktree of this repository matches '" +
        selector +
        "'. Registered: " +
        (known.length > 0 ? known : "none") +
        ". Create one first with 'orch workspace add --change <change> --task <task>'.",
    );
  }
  if (matches.length > 1) {
    throw new Error(
      "'" + selector + "' matches more than one registered worktree; pass the exact worktree path instead.",
    );
  }
  return toSwitchTarget(matches[0] as JsonObject);
}

function assertNothingPending(): void {
  if (switchState.pending !== undefined || switchState.dispatching) {
    throw new Error(
      "A worktree switch is already queued; stop here and wait for the replacement session before switching again.",
    );
  }
}

/**
 * The host SessionManager class, taken from the live instance so the extension
 * needs no import from the Pi runtime package. Missing statics are an error,
 * not a reason to fall back to printing a path.
 */
function resolveSessionManagerClass(context: ToolContext | undefined): SessionManagerClass {
  const manager = context === undefined ? undefined : context.sessionManager;
  const candidate = manager === undefined ? undefined : (manager as unknown as JsonObject)["constructor"];
  if (typeof candidate !== "function") {
    throw new Error(
      "This Pi version does not expose a host SessionManager; update Pi to switch worktree sessions.",
    );
  }
  const statics = candidate as unknown as JsonObject;
  if (typeof statics["create"] !== "function" || typeof statics["open"] !== "function") {
    throw new Error(
      "This Pi version does not expose SessionManager.create/open; update Pi to switch worktree sessions.",
    );
  }
  return candidate as unknown as SessionManagerClass;
}

function readBranchEntries(manager: SessionManagerView | undefined): unknown[] {
  if (manager === undefined || typeof manager.getBranch !== "function") {
    return [];
  }
  const branch = manager.getBranch();
  return Array.isArray(branch) ? branch : [];
}

function readLeafId(manager: SessionManagerView | undefined): string | null {
  if (manager === undefined || typeof manager.getLeafId !== "function") {
    return null;
  }
  return manager.getLeafId() ?? null;
}

/**
 * Derives a session for the target worktree and writes the conversation branch
 * into it. Only called after the target has been re-validated; any failure
 * here leaves the current session untouched.
 */
function prepareTargetSession(target: SwitchTarget, context: ToolContext): string {
  const api = resolveSessionManagerClass(context);
  const manager = context.sessionManager;
  const parentFile =
    manager !== undefined && typeof manager.getSessionFile === "function"
      ? manager.getSessionFile()
      : undefined;
  const branch = readBranchEntries(manager);
  const leaf = readLeafId(manager);
  const created = api.create(
    target.path,
    undefined,
    parentFile === undefined ? undefined : { parentSession: parentFile },
  );
  const file = typeof created.getSessionFile === "function" ? created.getSessionFile() : undefined;
  const header = typeof created.getHeader === "function" ? created.getHeader() : undefined;
  if (file === undefined || file === null || header === undefined || header === null) {
    throw new Error(
      "Pi could not prepare a session file for " + target.path + "; nothing was switched.",
    );
  }
  const lines = [header as unknown].concat(branch).map((entry) => JSON.stringify(entry));
  writeFileSync(file, lines.join("\n") + "\n", { flag: "wx", mode: 0o600 });
  const verified = api.open(file);
  const verifiedCwd = typeof verified.getCwd === "function" ? verified.getCwd() : "";
  if (!samePath(String(verifiedCwd), target.path)) {
    throw new Error(
      "Target session working directory does not match " +
        target.path +
        "; the prepared file is kept at " +
        file +
        " for inspection.",
    );
  }
  if (readLeafId(verified) !== leaf) {
    throw new Error(
      "Target session branch does not match the current conversation; the prepared file is kept at " +
        file +
        " for inspection.",
    );
  }
  return file;
}

interface SwitchReport {
  state: string;
  target: string;
  branch: string | null;
  head: string | null;
  session_file: string;
}

async function switchIntoTarget(
  target: SwitchTarget,
  selector: string,
  cwd: string,
  context: ToolContext,
): Promise<SwitchReport> {
  // Re-validate before anything is written: a target that left the registry in
  // the meantime aborts the switch with no session file on disk.
  const confirmed = selectRegisteredTarget(selector, cwd);
  if (!samePath(confirmed.path, target.path)) {
    throw new Error("The worktree target changed after selection; select it again.");
  }
  const switchSession = context.switchSession;
  if (typeof switchSession !== "function") {
    throw new Error(
      "This Pi host cannot replace the session from an extension command; update Pi, or run 'orch workspace switch " +
        target.path +
        "' from a shell and start Pi in that directory.",
    );
  }
  const file = prepareTargetSession(confirmed, context);
  const result = await switchSession.call(context, file, {
    withSession: async (replacement) => {
      const replacementCwd =
        replacement !== undefined && typeof replacement.cwd === "string" ? replacement.cwd : "";
      if (replacementCwd.length > 0 && !samePath(replacementCwd, target.path)) {
        throw new Error("Pi opened a different workspace than the requested worktree.");
      }
      if (replacement !== undefined && replacement.ui !== undefined) {
        replacement.ui.notify?.("Switched to " + target.path + ".", "info");
      }
    },
  });
  if (result !== undefined && result !== null && result.cancelled === true) {
    throw new Error("Switch cancelled; the prepared session file was kept at " + file + ".");
  }
  return {
    state: "switched",
    target: target.path,
    branch: target.branch,
    head: target.head,
    session_file: file,
  };
}

function notifyCommandError(context: ToolContext | undefined, error: unknown): void {
  if (context !== undefined && context.ui !== undefined) {
    context.ui.notify?.(errorMessage(error), "error");
  }
}

/** Forwards one /worktree invocation to 'orch workspace' without reprocessing. */
function runWorkspaceCommand(args: string[], context: ToolContext | undefined): void {
  const cwd = commandCwd(context);
  try {
    const result = runOrch(["workspace"].concat(args), cwd);
    const output = (result.stdout || result.stderr).trim();
    if (context !== undefined && context.ui !== undefined) {
      context.ui.notify?.(output.length > 0 ? output : "Done", "info");
    }
  } catch (error) {
    notifyCommandError(context, error);
    throw error;
  }
}

const BARE_WORKTREE_MUTATIONS = [
  "add",
  "remove",
  "move",
  "prune",
  "repair",
  "lock",
  "unlock",
];

const GIT_VALUE_FLAGS = [
  "-C",
  "-c",
  "--git-dir",
  "--work-tree",
  "--namespace",
  "--super-prefix",
];

/** Splits a shell command line into the segments each of which starts a command. */
function shellSegments(command: string): string[] {
  const segments: string[] = [];
  let current = "";
  let quote: string | null = null;
  let index = 0;
  while (index < command.length) {
    const character = command[index] as string;
    const next = index + 1 < command.length ? (command[index + 1] as string) : "";
    if (quote !== null) {
      if (character === quote) {
        quote = null;
      } else {
        current += character;
      }
      index += 1;
      continue;
    }
    if (character === '"' || character === "'") {
      quote = character;
      index += 1;
      continue;
    }
    const pair = character + next;
    if (pair === "&&" || pair === "||" || pair === "$(") {
      segments.push(current);
      current = "";
      index += 2;
      continue;
    }
    if (
      character === ";" ||
      character === "|" ||
      character === "&") {
      segments.push(current);
      current = "";
      index += 1;
      continue;
    }
    if (character === "\n" || character === "\r" || character === "(" || character === ")") {
      segments.push(current);
      current = "";
      index += 1;
      continue;
    }
    current += character;
    index += 1;
  }
  segments.push(current);
  return segments;
}

/**
 * Returns the 'worktree' subcommand of the git invocation in this word list,
 * skipping global git flags such as -C <dir> and --git-dir=<dir>.
 */
function gitWorktreeSubcommand(words: string[]): string | undefined {
  let index = 0;
  while (index < words.length) {
    const word = words[index] as string;
    const base = word.split("/").pop() ?? word;
    if (base === "git" || base === "git.exe") {
      break;
    }
    index += 1;
  }
  if (index >= words.length) {
    return undefined;
  }
  index += 1;
  while (index < words.length) {
    const word = words[index] as string;
    if (GIT_VALUE_FLAGS.indexOf(word) >= 0) {
      index += 2;
      continue;
    }
    if (word.charAt(0) === "-") {
      index += 1;
      continue;
    }
    break;
  }
  if (index >= words.length) {
    return undefined;
  }
  if (words[index] !== "worktree") {
    return undefined;
  }
  const subcommand = words[index + 1];
  if (subcommand === undefined || subcommand.charAt(0) === "-") {
    return undefined;
  }
  return subcommand;
}

/** Returns the blocked command form, or undefined when nothing is mutated. */
function detectBareWorktreeMutation(command: string): string | undefined {
  for (const segment of shellSegments(command)) {
    const words = splitCommandArgs(segment);
    if (words.length === 0) {
      continue;
    }
    const subcommand = gitWorktreeSubcommand(words);
    if (subcommand === undefined) {
      continue;
    }
    if (BARE_WORKTREE_MUTATIONS.indexOf(subcommand) >= 0) {
      return "git worktree " + subcommand;
    }
  }
  return undefined;
}

function bareWorktreeBlockReason(matched: string): string {
  return (
    "Blocked: '" +
    matched +
    "' edits the git worktree registry directly, so the orchestration metadata and session leases would silently disagree with the checkout. Use the worktree_add / worktree_remove / worktree_remove_batch / worktree_closeout tools, or run 'orch workspace add|remove|remove-batch|closeout' in a shell. Read-only commands such as 'git worktree list', 'git status' and 'git add' are still allowed."
  );
}

function shellCommandFromEvent(event: unknown): string | undefined {
  if (event === null || typeof event !== "object") {
    return undefined;
  }
  const record = event as JsonObject;
  const name = typeof record["toolName"] === "string" ? record["toolName"] : record["name"];
  if (name !== "bash" && name !== "shell" && name !== "terminal") {
    return undefined;
  }
  const input = record["input"];
  if (input === null || typeof input !== "object") {
    return undefined;
  }
  const command = (input as JsonObject)["command"];
  return typeof command === "string" ? command : undefined;
}

const SWITCH_TOOLS: ToolDefinition[] = [
  {
    name: "worktree_switch",
    label: "Worktree Switch",
    executionMode: "sequential",
    exposure: "model-only",
    description:
      "Switch this Pi session into an existing registered worktree. The target is re-validated against 'orch workspace list' and the conversation branch is copied into a new session whose working directory is that worktree. The switch runs after this reply settles, so stop after calling it. No worktree is created: use worktree_add first when the target does not exist.",
    parameters: {
      type: "object",
      additionalProperties: false,
      required: ["target"],
      properties: {
        target: {
          type: "string",
          description: "Exact registered branch name or absolute worktree path from worktree_list.",
        },
        cwd: { type: "string", description: "Optional working directory override." },
      },
    },
    async execute(_toolCallId, params, _signal, _onUpdate, context) {
      assertNothingPending();
      const cwd = toolCwd(params, context);
      const selector = requireString(params, "target", "worktree_switch");
      const target = selectRegisteredTarget(selector, cwd);
      if (samePath(target.path, cwd)) {
        return textResult("Already in " + target.path + ".", {
          state: "current",
          target: target.path,
          branch: target.branch,
        });
      }
      if (!switchDispatchSupported) {
        throw new Error(
          "worktree_switch needs Pi command registration, event hooks and sendUserMessage to replace the session, and this Pi version does not expose all of them. Run '/worktree switch " +
            target.path +
            "' in an interactive Pi session, or run 'orch workspace switch " +
            target.path +
            "' from a shell.",
        );
      }
      // Fail before queueing when the host SessionManager cannot be used at all.
      resolveSessionManagerClass(context);
      switchState.pending = {
        nonce: randomUUID(),
        selector,
        target,
        sessionId:
          context.sessionManager !== undefined && typeof context.sessionManager.getSessionId === "function"
            ? context.sessionManager.getSessionId()
            : undefined,
        generation: switchState.generation,
      };
      return {
        content: [
          {
            type: "text",
            text:
              "Switch queued for " +
              target.path +
              (target.branch === null ? "" : " (" + target.branch + ")") +
              ". Stop here; the session is replaced after this reply settles.",
          },
        ],
        details: {
          state: "queued",
          target: target.path,
          branch: target.branch,
          head: target.head,
          change: target.change,
        },
        terminate: true,
      };
    },
  },
];

function registerWorktreeCommands(pi: PiExtensionApi): void {
  if (typeof pi.registerCommand !== "function") {
    return;
  }
  pi.registerCommand("worktree", {
    description:
      "Forward arguments to 'orch workspace' (default: list); the CLI owns every worktree and lease decision.",
    async handler(rawArgs, context) {
      const parts = splitCommandArgs(rawArgs);
      const first = parts.length > 0 ? (parts[0] as string) : undefined;
      if (first === "help" || first === "--help" || first === "-h") {
        if (context !== undefined && context.ui !== undefined) {
          context.ui.notify?.(WORKTREE_COMMAND_USAGE, "info");
        }
        return;
      }
      runWorkspaceCommand(parts.length > 0 ? parts : ["list"], context);
    },
  });
  pi.registerCommand("worktree-add", {
    description:
      "Shortcut for '/worktree add': forward the arguments to 'orch workspace add' and report the resulting path.",
    async handler(rawArgs, context) {
      const parts = splitCommandArgs(rawArgs);
      if (parts.length === 0) {
        throw new Error(
          "/worktree-add needs the same arguments as 'orch workspace add' (for example: /worktree-add --change <change> --task <task>).",
        );
      }
      runWorkspaceCommand(["add"].concat(parts), context);
    },
  });
  pi.registerCommand("worktree-switch-approved", {
    description:
      "Internal dispatcher for a queued worktree switch; the target was fixed and re-validated before dispatch.",
    async handler(rawArgs, context) {
      const nonce = rawArgs.trim();
      const pending = switchState.pending;
      if (!switchState.dispatching || pending === undefined || pending.nonce !== nonce) {
        return;
      }
      if (pending.generation !== switchState.generation) {
        switchState.pending = undefined;
        switchState.dispatching = false;
        return;
      }
      const sessionId =
        context.sessionManager !== undefined && typeof context.sessionManager.getSessionId === "function"
          ? context.sessionManager.getSessionId()
          : undefined;
      if (pending.sessionId !== undefined && sessionId !== pending.sessionId) {
        switchState.pending = undefined;
        switchState.dispatching = false;
        return;
      }
      switchState.pending = undefined;
      try {
        if (context === undefined) {
          throw new Error("The worktree switch needs a Pi command context.");
        }
        if (typeof context.waitForIdle === "function") {
          await context.waitForIdle();
        }
        if (typeof context.isIdle === "function" && context.isIdle() !== true) {
          throw new Error("Pi is not idle; request the switch again from the current workspace.");
        }
        await switchIntoTarget(pending.target, pending.selector, commandCwd(context), context);
      } catch (error) {
        notifyCommandError(context, error);
      } finally {
        switchState.dispatching = false;
      }
    },
  });
}

function registerWorktreeHooks(pi: PiExtensionApi): void {
  if (typeof pi.on !== "function") {
    return;
  }
  pi.on("session_start", () => {
    resetSwitchState();
  });
  pi.on("agent_settled", (event) => {
    const record = event !== null && typeof event === "object" ? (event as JsonObject) : undefined;
    if (record !== undefined && record["aborted"] === true) {
      switchState.pending = undefined;
      switchState.dispatching = false;
      return undefined;
    }
    const pending = switchState.pending;
    if (pending === undefined || switchState.dispatching) {
      return undefined;
    }
    if (pending.generation !== switchState.generation) {
      switchState.pending = undefined;
      return undefined;
    }
    if (typeof pi.sendUserMessage !== "function") {
      switchState.pending = undefined;
      return undefined;
    }
    switchState.dispatching = true;
    pi.sendUserMessage("/worktree-switch-approved " + pending.nonce, {
      expandPromptTemplates: true,
    });
    return undefined;
  });
  pi.on("tool_call", (event) => {
    if (switchState.pending !== undefined || switchState.dispatching) {
      return {
        block: true,
        reason:
          "A worktree switch is queued; stop here and let the session be replaced before calling more tools.",
        terminate: true,
      };
    }
    const command = shellCommandFromEvent(event);
    if (command === undefined) {
      return undefined;
    }
    const matched = detectBareWorktreeMutation(command);
    if (matched === undefined) {
      return undefined;
    }
    return { block: true, reason: bareWorktreeBlockReason(matched) };
  });
}

function registerWorktreeSessionSurface(pi: PiExtensionApi): void {
  switchDispatchSupported =
    typeof pi.registerCommand === "function" &&
    typeof pi.on === "function" &&
    typeof pi.sendUserMessage === "function";
  registerTools(pi, SWITCH_TOOLS);
  registerWorktreeCommands(pi);
  registerWorktreeHooks(pi);
}

PI_ORCH_SETUP.push(registerWorktreeSessionSurface);

// ---------------------------------------------------------------------------
// Orchestrator tools: dispatch, batch status and peer observation
// ---------------------------------------------------------------------------

/**
 * One dispatch envelope recorded by orch_dispatch. Only the document the CLI
 * printed is kept: queue, conflict and count figures are read back from
 * detail.batch on demand, never recomputed.
 */
interface DispatchRecord {
  change: string;
  args: string[];
  exitCode: number;
  recordedAt: string;
  envelope: JsonObject;
}

/**
 * Projection of one 'orch run --json' envelope. Every field is a copy of a CLI
 * field or null when the envelope does not carry it, so the shape is stable for
 * machine consumers and nothing is inferred locally.
 */
type DispatchFigures = {
  schema_version: number | null;
  ok: boolean;
  operation: string | null;
  outcome: string;
  change: string;
  mode: string;
  counts: JsonObject | null;
  queue: JsonObject | null;
  conflicts: number | null;
  dispatched: string[] | null;
  task: JsonObject | null;
  driver: JsonObject | null;
  workspace: JsonObject | null;
  writeback: JsonObject | null;
  driver_outcome: string | null;
};

let lastDispatch: DispatchRecord | undefined;

const DISPATCH_DRIVERS = ["orca", "herdr", "plain"];
const DISPATCH_WORKER_PROFILES = ["auto", "single-role", "planner-executor"];

/**
 * Runs orch without the checked wrapper. 'orch run' exits non-zero for a
 * needs_human batch while still printing a complete envelope, so the caller
 * decides whether a non-zero exit is a diagnostic or a hard failure.
 */
function runOrchRaw(args: string[], cwd: string): CliResult {
  return runCli(
    resolveCli(process.env, "ORCH_BIN", "ORCH_CLI_ARGS", "orch"),
    args,
    cwd,
    process.env,
  );
}

function enumArgument(
  input: JsonObject,
  key: string,
  allowed: readonly string[],
  tool: string,
): string | undefined {
  const value = optionalStringValue(input, key);
  if (value === undefined) {
    return undefined;
  }
  if (allowed.indexOf(value) < 0) {
    throw new Error(
      tool +
        " '" +
        key +
        "' must be one of: " +
        allowed.join(", ") +
        " (received '" +
        value +
        "').",
    );
  }
  return value;
}

function positiveIntegerArgument(
  input: JsonObject,
  key: string,
  tool: string,
): number | undefined {
  const value = input[key];
  if (value === undefined || value === null) {
    return undefined;
  }
  if (typeof value !== "number" || !Number.isInteger(value) || value < 1) {
    throw new Error(tool + " '" + key + "' must be a positive integer when provided.");
  }
  return value;
}

/** Builds the exact 'orch run' argument list; every value comes from the caller. */
function buildDispatchArgs(input: JsonObject, change: string): string[] {
  const args: string[] = [change];
  pushValue(args, "--task", optionalStringValue(input, "task"));
  pushValue(
    args,
    "--driver",
    enumArgument(input, "driver", DISPATCH_DRIVERS, "orch_dispatch"),
  );
  const parallel = positiveIntegerArgument(input, "parallel", "orch_dispatch");
  if (parallel !== undefined) {
    args.push("--parallel", String(parallel));
  }
  pushValue(
    args,
    "--worker-profile",
    enumArgument(input, "workerProfile", DISPATCH_WORKER_PROFILES, "orch_dispatch"),
  );
  pushValue(args, "--model", optionalStringValue(input, "model"));
  pushValue(args, "--effort", optionalStringValue(input, "effort"));
  pushFlag(args, "--dry-run", optionalBooleanValue(input, "dryRun"));
  args.push("--json");
  return args;
}

function numberField(source: JsonObject, key: string): number | null {
  const value = source[key];
  return typeof value === "number" && Number.isFinite(value) ? value : null;
}

function listLength(source: JsonObject, key: string): number {
  const value = source[key];
  return Array.isArray(value) ? value.length : 0;
}

function stringList(source: JsonObject, key: string): string[] | null {
  const value = source[key];
  if (!Array.isArray(value)) {
    return null;
  }
  return value.filter((item): item is string => typeof item === "string");
}

function dispatchFigures(envelope: JsonObject, change: string): DispatchFigures {
  const detail = asObject(envelope["detail"]);
  const batch = asObject(detail["batch"]);
  const counts = asObject(batch["counts"]);
  const queue = asObject(batch["queue"]);
  const task = asObject(detail["task"]);
  const driver = asObject(detail["driver"]);
  const workspace = asObject(detail["workspace"]);
  const writeback = asObject(detail["writeback"]);

  let mode = "single";
  if (Object.keys(batch).length > 0) {
    mode = "batch";
  } else if (detail["dry_run"] === true) {
    mode = "plan";
  } else if (Object.keys(detail).length === 0) {
    mode = "unknown";
  }

  return {
    schema_version: numberField(envelope, "schema_version"),
    ok: envelope["ok"] === true,
    operation: stringField(envelope, "operation") ?? null,
    outcome: stringField(envelope, "outcome") ?? "unknown",
    change,
    mode,
    counts:
      Object.keys(counts).length === 0
        ? null
        : {
            total: numberField(counts, "total"),
            success: numberField(counts, "success"),
            failure: numberField(counts, "failure"),
            blocked: numberField(counts, "blocked"),
            evidence_insufficient: numberField(counts, "evidenceInsufficient"),
            error: numberField(counts, "error"),
          },
    queue:
      Object.keys(queue).length === 0
        ? null
        : {
            total: numberField(queue, "total") ?? 0,
            conflict: listLength(queue, "conflict"),
            resource: listLength(queue, "resource"),
            capacity: listLength(queue, "capacity"),
          },
    conflicts: numberField(batch, "conflicts"),
    dispatched: stringList(batch, "dispatched"),
    task:
      Object.keys(task).length === 0
        ? null
        : {
            org_id: stringField(task, "org_id") ?? null,
            position: stringField(task, "position") ?? null,
            title: stringField(task, "title") ?? null,
          },
    driver:
      Object.keys(driver).length === 0
        ? null
        : { name: stringField(driver, "name") ?? null, capabilities: driver["capabilities"] ?? null },
    workspace:
      Object.keys(workspace).length === 0
        ? null
        : {
            path: stringField(workspace, "path") ?? null,
            branch: stringField(workspace, "branch") ?? null,
            created: workspace["created"] === true,
          },
    writeback:
      Object.keys(writeback).length === 0
        ? null
        : {
            evidence_action: stringField(writeback, "evidence_action") ?? null,
            evidence_result: stringField(writeback, "evidence_result") ?? null,
            task_state: stringField(writeback, "task_state") ?? null,
          },
    driver_outcome: stringField(detail, "driver_outcome") ?? null,
  };
}

/**
 * Advice attached to a dispatch result. This is wording only: every branch
 * restates the CLI outcome the caller has to act on and never decides what the
 * next task or workspace should be.
 */
function nextStepsForOutcome(
  outcome: string,
  change: string,
  task: string | undefined,
): string[] {
  const retry =
    "orch run " + change + (task === undefined ? "" : " --task " + task) + " --json";
  if (outcome === "success") {
    return [
      "The CLI reported success; confirm from the writeback fields whether the task reached DONE.",
      "Call orch_status for the batch counts, or call orch_dispatch again for the next runnable task.",
    ];
  }
  if (outcome === "needs_human") {
    return [
      "The dispatch needs a human decision; read the worker output and the diagnostics above before retrying.",
      "Retry with: " + retry + ".",
      "Abort the attempt manually if it should not continue.",
    ];
  }
  if (outcome === "usage_error") {
    return [
      "The CLI rejected the arguments; fix the flagged option and call orch_dispatch again.",
      "Run 'orch run --help' for the accepted options.",
    ];
  }
  if (outcome === "not_found") {
    return [
      "The CLI could not resolve the change or the selected task; nothing was dispatched.",
      "Check the change id and the runnable task selectors, then retry:",
      retry,
    ];
  }
  if (outcome === "runtime_unavailable") {
    return [
      "No usable driver or workspace runtime answered; start the requested driver before retrying.",
      "Run 'orch run --help' for the driver names and their requirements.",
    ];
  }
  return [
    "The outcome is not one this extension knows; read the envelope and diagnostics above before retrying.",
    "Retry with: " + retry + ".",
  ];
}

const ORCHESTRATOR_TOOLS: ToolDefinition[] = [
  {
    name: "orch_dispatch",
    label: "Orchestrator Dispatch",
    executionMode: "sequential",
    description:
      "Dispatch one runnable task of a change by running 'orch run <change> --json' through the orch CLI and report the envelope core fields, batch counts, diagnostics and the CLI's suggested next step. Task selection, arbitration, workspace provisioning and write-back all stay inside the CLI.",
    parameters: {
      type: "object",
      additionalProperties: false,
      required: ["change"],
      properties: {
        change: {
          type: "string",
          description: "Change id to dispatch from; the first argument of 'orch run'.",
        },
        task: {
          type: "string",
          description: "Specific runnable task selector, for example id:<org-id> (--task).",
        },
        driver: {
          type: "string",
          enum: DISPATCH_DRIVERS,
          description: "Driver to use (--driver). Default is the CLI default.",
        },
        parallel: {
          type: "number",
          description: "Concurrency limit, a positive integer (--parallel).",
        },
        workerProfile: {
          type: "string",
          enum: DISPATCH_WORKER_PROFILES,
          description: "Worker role profile (--worker-profile).",
        },
        model: { type: "string", description: "Model for the worker role assignment (--model)." },
        effort: { type: "string", description: "Reasoning effort for the worker role assignment (--effort)." },
        dryRun: {
          type: "boolean",
          description: "Print the planned commands without side effects (--dry-run).",
        },
        cwd: { type: "string", description: "Optional working directory override." },
      },
    },
    async execute(_toolCallId, params, _signal, _onUpdate, context) {
      const cwd = toolCwd(params, context);
      const change = requireString(params, "change", "orch_dispatch");
      const task = optionalStringValue(params, "task");
      const args = ["run"].concat(buildDispatchArgs(params, change));
      const result = runOrchRaw(args, cwd);
      const stdout = result.stdout.trim();
      if (stdout.length === 0) {
        throw new CliError(
          result.command,
          result.args,
          "exit_" + result.exitCode,
          result.exitCode,
          (result.stderr || "").trim() || "no output",
        );
      }
      const parsed = parseCliJson<unknown>(result);
      if (parsed === null || typeof parsed !== "object" || Array.isArray(parsed)) {
        throw new CliError(
          result.command,
          result.args,
          "invalid_envelope",
          result.exitCode,
          "'orch run --json' must print one JSON envelope object.",
        );
      }
      const envelope = parsed as JsonObject;
      if (
        typeof envelope["operation"] !== "string" ||
        typeof envelope["outcome"] !== "string"
      ) {
        throw new CliError(
          result.command,
          result.args,
          "invalid_envelope",
          result.exitCode,
          "'orch run --json' printed a JSON document without 'operation' and 'outcome'.",
        );
      }
      const figures = dispatchFigures(envelope, change);
      if (figures.mode !== "plan") {
        lastDispatch = {
          change,
          args: result.args,
          exitCode: result.exitCode,
          recordedAt: new Date().toISOString(),
          envelope,
        };
      }
      const diagnostics = (result.stderr || "").trim();
      const details: JsonObject = {
        ...figures,
        state: figures.mode === "plan" ? "plan" : "dispatched",
        exit_code: result.exitCode,
        command: "orch " + args.join(" "),
        diagnostics: diagnostics.length > 0 ? diagnostics : null,
        next_steps: nextStepsForOutcome(figures.outcome, change, task),
      };
      return textResult(formatResult(details), details);
    },
  },
  {
    name: "orch_status",
    label: "Orchestrator Status",
    description:
      "Report the queue, conflict and count figures of the last dispatch this session observed, read back from the 'orch run --json' envelope. When no dispatch has been observed it says so explicitly instead of returning an empty success.",
    parameters: {
      type: "object",
      additionalProperties: false,
      properties: {
        includeEnvelope: {
          type: "boolean",
          description: "Include the raw envelope recorded for the last dispatch.",
        },
      },
    },
    async execute(_toolCallId, params, _signal, _onUpdate, _context) {
      const includeEnvelope = optionalBooleanValue(params, "includeEnvelope");
      const record = lastDispatch;
      if (record === undefined) {
        const message =
          "No dispatch is in progress in this session: orch_dispatch has not returned an envelope yet and 'orch run' is the only dispatch entry point this extension has. Start one with orch_dispatch (it runs 'orch run <change> --json') and ask again.";
        const idle: JsonObject = {
          state: "none",
          dispatches_observed: 0,
          counts: null,
          queue: null,
          conflicts: null,
          message,
          next_steps: [
            "Call orch_dispatch with the change id to start a dispatch.",
            "Run 'orch run --help' for task, driver and parallelism options.",
          ],
        };
        return textResult(message, idle);
      }
      const figures = dispatchFigures(record.envelope, record.change);
      const message =
        "Last dispatch observed in this session: change '" +
        record.change +
        "', outcome " +
        figures.outcome +
        ", mode " +
        figures.mode +
        ". Figures below come from that 'orch run --json' envelope; queue and conflict detail is only present when the CLI dispatched a batch.";
      const details: JsonObject = {
        ...figures,
        state: "reported",
        recorded_at: record.recordedAt,
        exit_code: record.exitCode,
        command: "orch " + record.args.join(" "),
        message,
      };
      if (includeEnvelope) {
        details["envelope"] = record.envelope;
      }
      const summary =
        figures.counts === null
          ? message
          : message +
            " Counts: " +
            JSON.stringify(figures.counts) +
            " queue: " +
            JSON.stringify(figures.queue) +
            " conflicts: " +
            String(figures.conflicts);
      return textResult(summary, details);
    },
  },
  {
    name: "orch_agents",
    label: "Orchestrator Agents",
    description:
      "Observe visible assistants and occupancy through 'orch workspace agents', the same CLI view worktree_agents uses, and report the payload together with an explicit coverage note. An empty observation is reported as unknown coverage, not as proof that no other assistant exists.",
    parameters: {
      type: "object",
      additionalProperties: false,
      properties: {
        brief: { type: "boolean", description: "Request the single-line summary (--brief)." },
        selfAddress: {
          type: "string",
          description: "Optional caller terminal/session address (--self-address).",
        },
        cwd: { type: "string", description: "Optional working directory override." },
      },
    },
    async execute(_toolCallId, params, _signal, _onUpdate, context) {
      const cwd = toolCwd(params, context);
      const brief = optionalBooleanValue(params, "brief");
      const args: string[] = ["agents"];
      pushFlag(args, "--brief", brief);
      pushValue(args, "--self-address", optionalStringValue(params, "selfAddress"));
      if (brief) {
        const summary = runOrch(["workspace"].concat(args), cwd).stdout.trim();
        const details: JsonObject = { summary, source: "orch workspace agents --brief" };
        return textResult(summary, details);
      }
      const payload = runWorkspaceJson<JsonObject>(args, cwd);
      const detail = workspaceDetail(payload);
      const entries = detailArray(payload, [
        "same",
        "sameWorktreePeers",
        "agents",
        "worktrees",
        "items",
      ]);
      const observedCoverage = detailField(payload, "coverage") ?? "unknown";
      const unobservable =
        detail["unobservable"] === true ||
        payload["unobservable"] === true ||
        observedCoverage === "unknown";
      const coverage =
        entries.length > 0
          ? "Observation returned " +
            String(entries.length) +
            " entr" +
            (entries.length === 1 ? "y" : "ies") +
            " from 'orch workspace agents --json' (same-worktree peers, coverage: " +
            observedCoverage +
            ")."
          : unobservable
            ? "Observation returned no observable same-worktree peers and its coverage is " +
              observedCoverage +
              ". That is not proof there are none: coverage depends on the channels the CLI can reach from this host."
            : "Observation returned no visible assistants in this worktree (coverage: " +
              observedCoverage +
              "). That is not proof there are none: coverage depends on the channels the CLI can reach from this host.";
      const details: JsonObject = {
        payload,
        coverage,
        observed: entries.length,
        other_worktree_peers: firstArray(detail, [
          "other",
          "otherWorktreePeers",
        ]).length,
        coverage_state: observedCoverage,
        unobservable,
        observed_by: detail["observed_by"] ?? null,
        source: "orch workspace agents --json",
      };
      return textResult(coverage + "\n\n" + formatResult(payload), details);
    },
  },
];

/**
 * The recorded dispatch is per session: a new session starts without one, so
 * orch_status keeps saying "none" until this session actually dispatches. A
 * dry run is not recorded, because it dispatches nothing.
 */
function registerOrchestratorSurface(pi: PiExtensionApi): void {
  registerTools(pi, ORCHESTRATOR_TOOLS);
  if (typeof pi.on === "function") {
    pi.on("session_start", () => {
      lastDispatch = undefined;
      return undefined;
    });
  }
}

PI_ORCH_SETUP.push(registerOrchestratorSurface);

// ---------------------------------------------------------------------------
// Session-start peer notice and post-archive cleanup reminder
// ---------------------------------------------------------------------------

const PEER_NOTICE_CUSTOM_TYPE = "orch-peers";

/**
 * Per-session latch: the observation runs before the first request and the
 * notice is injected at most once, so a long session never re-injects it after
 * every turn.
 */
let peerObserved = false;

interface PeerNotice {
  inject: boolean;
  content: string;
  details: JsonObject;
}

interface PendingArchiveCall {
  command: string;
  archived: string | null;
}

/** Archive runs seen by tool_call, waiting for their tool_result. */
const pendingArchiveCalls: Record<string, PendingArchiveCall> = {};

function hookCwd(context: unknown): string {
  if (context !== null && typeof context === "object") {
    const cwd = (context as JsonObject)["cwd"];
    if (typeof cwd === "string" && cwd.length > 0) {
      return cwd;
    }
  }
  return process.cwd();
}

/**
 * Per-source observation buckets from an 'orch workspace agents --json'
 * envelope; the CLI reports them under detail.sources.
 */
function peerSourcesOf(payload: JsonObject): JsonObject {
  const inside = asObject(workspaceDetail(payload)["sources"]);
  return Object.keys(inside).length > 0 ? inside : asObject(payload["sources"]);
}

/**
 * Same-worktree entries from an 'orch workspace agents --json' envelope. The
 * CLI reports a PeerObservation document under detail (the 'same' bucket is
 * the same-worktree view; detail.agents also holds neighbours), plus per-source
 * 'same' buckets. A flat payload shape is accepted too so a partial CLI
 * upgrade does not turn into a false 'no peers' answer.
 */
function peerEntriesFromPayload(payload: JsonObject): JsonObject[] {
  const detail = workspaceDetail(payload);
  for (const candidate of [detail, payload]) {
    if (Array.isArray(candidate["same"])) {
      return asObjectArray(candidate["same"]);
    }
    if (Array.isArray(candidate["sameWorktreePeers"])) {
      return asObjectArray(candidate["sameWorktreePeers"]);
    }
  }
  const sources = peerSourcesOf(payload);
  const collected: JsonObject[] = [];
  for (const key of Object.keys(sources)) {
    collected.push(...asObjectArray(asObject(sources[key])["same"]));
  }
  if (collected.length > 0) {
    return collected;
  }
  return detailArray(payload, ["peers", "agents", "worktrees", "items"]);
}

/** One line per observation source, so the notice can state its coverage. */
function peerSourceLines(payload: JsonObject): string[] {
  const sources = peerSourcesOf(payload);
  const lines: string[] = [];
  for (const key of Object.keys(sources)) {
    const source = asObject(sources[key]);
    const status = stringField(source, "status") ?? "unknown";
    const same = Array.isArray(source["same"]) ? (source["same"] as unknown[]).length : 0;
    const reason = stringField(source, "reason");
    lines.push(
      key +
        "=" +
        status +
        " (" +
        String(same) +
        " same-worktree" +
        (reason === undefined ? "" : ", " + reason) +
        ")",
    );
  }
  return lines;
}

/**
 * Builds the session-start notice. Errors from the CLI become an 'unavailable'
 * notice, never an exception: an observation that could not look is not
 * evidence that nobody else is there, and it must not stop the session.
 */
function buildPeerNotice(cwd: string): PeerNotice {
  const source = "orch workspace agents --json";
  let payload: JsonObject;
  try {
    payload = runWorkspaceJson<JsonObject>(["agents"], cwd);
  } catch (error) {
    const reason = errorMessage(error);
    return {
      inject: true,
      content: [
        "Peer observation was unavailable at session start (" + source + " failed): " + reason,
        "That is not proof that no other assistant exists: another session may be editing this worktree right now. Coverage is unknown, so assume shared ownership until the CLI answers, and keep the session going.",
      ].join("\n"),
      details: { state: "unavailable", reason, source },
    };
  }

  const entries = peerEntriesFromPayload(payload);
  const detail = workspaceDetail(payload);
  const coverage = detailField(payload, "coverage") ?? "unknown";
  const unobservable =
    detail["unobservable"] === true ||
    payload["unobservable"] === true ||
    coverage === "unknown";
  const sources = peerSourceLines(payload);
  const coverageLine =
    "Coverage: " +
    coverage +
    ". Source: " +
    source +
    (sources.length > 0 ? " (sources: " + sources.join("; ") + ")" : " (the CLI reported no per-source detail)") +
    ".";
  const details: JsonObject = {
    state: entries.length > 0 ? "peers" : unobservable ? "unavailable" : "clean",
    peers: entries.length,
    coverage,
    sources: sources,
    source,
  };

  if (entries.length > 0) {
    return {
      inject: true,
      content: [
        "Same-worktree peers: " +
          String(entries.length) +
          " visible assistant(s) were observed at session start in this worktree.",
        coverageLine,
        "Another session shares this checkout: coordinate before editing shared files, and take a write lease before a long edit.",
        "This notice is injected once per session; call orch_agents for a fresh observation.",
      ].join("\n"),
      details,
    };
  }

  if (unobservable) {
    return {
      inject: true,
      content: [
        "Peer observation did not cover this worktree at session start.",
        coverageLine,
        "That is not proof that no other assistant exists; assume shared ownership until 'orch workspace agents --json' answers, and continue the session normally.",
      ].join("\n"),
      details,
    };
  }

  return { inject: false, content: "", details };
}

/**
 * Returns the archived change when the shell command line runs
 * 'openspec archive <change>'; undefined otherwise. Only the command text is
 * inspected, so the reminder never claims an archive that did not run.
 */
function openSpecArchiveCommand(command: string): PendingArchiveCall | undefined {
  for (const segment of shellSegments(command)) {
    const words = splitCommandArgs(segment);
    if (words.length === 0) {
      continue;
    }
    let index = 0;
    while (index < words.length) {
      const base = (words[index] as string).split("/").pop() ?? "";
      if (base === "openspec" || base === "openspec.exe") {
        break;
      }
      index += 1;
    }
    if (index >= words.length) {
      continue;
    }
    const rest = words.slice(index + 1);
    const archiveIndex = rest.indexOf("archive");
    if (archiveIndex < 0) {
      continue;
    }
    const targets = rest
      .slice(archiveIndex + 1)
      .filter((word) => word.length > 0 && word.charAt(0) !== "-");
    return {
      command: segment.trim(),
      archived: targets.length > 0 ? (targets[targets.length - 1] as string) : null,
    };
  }
  return undefined;
}

interface CleanupAdvice {
  text: string;
  target: string;
  change: string;
  archived: string | null;
}

/**
 * Builds the post-archive reminder. It is produced only inside a registered
 * worktree that is not the primary checkout and that carries a bound change;
 * the primary checkout and unbound worktrees produce nothing, so an archive on
 * main never turns into a closeout instruction.
 */
function buildArchiveCleanupAdvice(
  cwd: string,
  archived: string | null,
): CleanupAdvice | undefined {
  let payload: JsonObject;
  try {
    payload = runWorkspaceJson<JsonObject>(["list"], cwd);
  } catch (error) {
    // Without the CLI view the worktree state is unknown; staying silent is
    // better than advising a closeout for a checkout this session cannot see.
    return undefined;
  }
  const current = findCurrentWorktree(worktreeEntries(payload), cwd);
  if (current === undefined) {
    return undefined;
  }
  const mainPath =
    detailField(payload, "main_worktree") ?? detailField(payload, "repo_root");
  const currentPath = stringField(current, "path");
  const primary =
    current["primary"] === true ||
    current["main"] === true ||
    (mainPath !== undefined &&
      currentPath !== undefined &&
      samePath(currentPath, mainPath));
  if (primary) {
    return undefined;
  }
  const change = stringField(current, "change");
  if (change === undefined) {
    return undefined;
  }
  const target = stringField(current, "branch") ?? currentPath;
  if (target === undefined) {
    return undefined;
  }
  const archivedLine =
    archived === null || archived === change
      ? ""
      : " The archived change id was '" + archived + "'.";
  return {
    target,
    change,
    archived,
    text: [
      "Cleanup reminder: 'openspec archive' finished while this session runs in the independent worktree '" +
        target +
        "', which is bound to change '" +
        change +
        "'." +
        archivedLine,
      "Finish the worktree lifecycle here: once the work is merged, run 'orch workspace closeout " +
        target +
        "'; to drop the checkout locally without keeping the branch, run 'orch workspace remove " +
        target +
        " --keep-branch'.",
      "Then continue from the primary checkout instead of opening another change in this worktree.",
    ].join("\n"),
  };
}

function registerPeerAndArchiveHooks(pi: PiExtensionApi): void {
  if (typeof pi.on !== "function") {
    return;
  }

  pi.on("session_start", () => {
    peerObserved = false;
    for (const key of Object.keys(pendingArchiveCalls)) {
      delete pendingArchiveCalls[key];
    }
    return undefined;
  });

  pi.on("before_agent_start", (_event, context) => {
    if (peerObserved) {
      return undefined;
    }
    peerObserved = true;
    const notice = buildPeerNotice(hookCwd(context));
    if (!notice.inject) {
      return undefined;
    }
    return {
      message: {
        customType: PEER_NOTICE_CUSTOM_TYPE,
        content: notice.content,
        display: false,
      },
    };
  });

  pi.on("tool_call", (event) => {
    const command = shellCommandFromEvent(event);
    if (command === undefined) {
      return undefined;
    }
    const archive = openSpecArchiveCommand(command);
    if (archive === undefined) {
      return undefined;
    }
    const record = event !== null && typeof event === "object" ? (event as JsonObject) : {};
    const toolCallId = stringField(record, "toolCallId");
    if (toolCallId === undefined) {
      return undefined;
    }
    pendingArchiveCalls[toolCallId] = archive;
    return undefined;
  });

  pi.on("tool_result", (event, context) => {
    const record = event !== null && typeof event === "object" ? (event as JsonObject) : {};
    const toolCallId = stringField(record, "toolCallId");
    if (toolCallId === undefined) {
      return undefined;
    }
    const pending = pendingArchiveCalls[toolCallId];
    if (pending === undefined) {
      return undefined;
    }
    delete pendingArchiveCalls[toolCallId];
    if (record["isError"] === true) {
      return undefined;
    }
    const advice = buildArchiveCleanupAdvice(hookCwd(context), pending.archived);
    if (advice === undefined) {
      return undefined;
    }
    const content = Array.isArray(record["content"])
      ? (record["content"] as JsonObject[])
      : [];
    const patch: JsonObject = {
      content: content.concat([{ type: "text", text: advice.text }]),
      details: {
        ...asObject(record["details"]),
        orch_cleanup: {
          change: advice.change,
          worktree: advice.target,
          archived: advice.archived,
          closeout_command: "orch workspace closeout " + advice.target,
          remove_command: "orch workspace remove " + advice.target + " --keep-branch",
        },
      },
    };
    if (record["structuredContent"] !== undefined) {
      patch["structuredContent"] = record["structuredContent"];
    }
    return patch;
  });
}

PI_ORCH_SETUP.push(registerPeerAndArchiveHooks);
