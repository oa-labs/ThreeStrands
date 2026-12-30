import { readdirSync, readFileSync, statSync } from "node:fs";
import { join, relative, resolve, sep } from "node:path";
import * as ts from "typescript";
import { describe, expect, it } from "vitest";

/**
 * Every frontend test runs against the demo client, so a mistyped command name,
 * renamed argument key, missing required parameter, or dead native command
 * would otherwise escape unit tests. This suite parses the frontend with the
 * TypeScript AST parser and the Rust backend's `#[tauri::command]` signatures
 * and `generate_handler!` lists, checking:
 *
 * 1. Exact bijection between invoked commands, `generate_handler!` entries,
 *    and defined `#[tauri::command]` functions on both desktop and mobile.
 * 2. Every `invoke` / `invokeWithPolicy` / `invokeAi` (and `client.ts`'s
 *    `read` / `complete`) call site uses statically inspectable argument keys
 *    matching the Rust parameter names (respecting `rename_all = "snake_case"`)
 *    and requiredness (`Option<...>` vs required).
 * 3. `invokeAi` calls and `AiConfigCommand` match Rust's `AiInvocationConfig`
 *    struct fields and per-command generic `Model` / `Reasoning` requiredness.
 * 4. Raw `tauri::ipc::Request` commands send a `Uint8Array` body and the exact
 *    header names Rust reads from the request.
 *
 * Dynamic command names are allowed only inside the four forwarding wrapper
 * functions (see `ALLOWED_DYNAMIC_WRAPPERS`); any other dynamic call site fails.
 * `plugin:` names belong to Tauri plugins, not `generate_handler!`, and are
 * excluded.
 */

const root = process.cwd();

const ALLOWED_DYNAMIC_WRAPPERS: Readonly<Record<string, ReadonlySet<string>>> = {
  "src/invoke.ts": new Set(["invokeWithPolicy"]),
  "src/aiRequests.ts": new Set(["invokeAiRequest"]),
  "src/data/client.ts": new Set(["read", "complete"]),
};

const CORRESPONDENCE_COMMANDS = [
  "sender_identity", "scheduling_info", "schedule_choices", "schedule_draft", "reschedule_send",
  "send_scheduled_now", "list_scheduled_summaries", "create_draft", "draft_handoff",
  "draft_handoff_status", "create_draft_from_sent", "set_draft_account", "list_identities",
  "set_draft_from", "save_draft", "list_drafts", "list_draft_summaries", "get_draft", "discard_draft",
  "restore_draft", "push_draft", "resolve_draft_conflict", "queue_draft", "list_outbox",
  "list_outbox_summaries", "get_outbox_item", "cancel_send", "recover_send", "reconcile_send",
  "attach_files", "attach_inline_image", "read_inline_image", "remove_attachment", "fetch_attachment",
];

type RustParam = {
  rustName: string;
  jsName: string;
  optional: boolean;
  rawType: string;
};

type AiConfigContract = {
  modelOptional: boolean;
  reasoningOptional: boolean;
};

type RustCommand = {
  name: string;
  file: string;
  params: RustParam[];
  isRawRequest: boolean;
  rawHeaders: Set<string>;
  aiConfig: AiConfigContract | null;
};

type ArgSpec =
  | { kind: "none"; required: Set<string>; possible: Set<string> }
  | { kind: "object"; required: Set<string>; possible: Set<string> }
  | { kind: "raw" }
  | { kind: "unknown"; text: string };

type RawHeadersSpec =
  | { kind: "known"; keys: Set<string> }
  | { kind: "unknown"; text: string };

type InvokeCall = {
  command: string;
  callee: string;
  file: string;
  line: number;
  argsSpec: ArgSpec;
  rawHeadersSpec: RawHeadersSpec | null;
};

function toPosixRelative(filePath: string): string {
  return relative(root, filePath).split(sep).join("/");
}

function sourceFiles(dir: string): string[] {
  return readdirSync(dir).flatMap((entry) => {
    const path = join(dir, entry);
    if (statSync(path).isDirectory()) return entry === "node_modules" ? [] : sourceFiles(path);
    return /\.tsx?$/.test(entry) && !/\.test\.tsx?$/.test(entry) ? [path] : [];
  });
}

function rustSourceFiles(dir: string): string[] {
  const skipped = resolve(root, "src-tauri/src/tests");
  return readdirSync(dir).flatMap((entry) => {
    const path = join(dir, entry);
    if (resolve(path) === skipped) return [];
    if (statSync(path).isDirectory()) return rustSourceFiles(path);
    return entry.endsWith(".rs") ? [path] : [];
  });
}

function snakeToCamel(name: string): string {
  return name.replace(/_([a-z0-9])/g, (_, ch: string) => ch.toUpperCase());
}

function isOptionType(rawType: string): boolean {
  return /^(?:std::option::)?Option\s*</.test(rawType.trim());
}

function splitTopLevel(input: string): string[] {
  const parts: string[] = [];
  let current = "";
  let angle = 0;
  let paren = 0;
  let bracket = 0;
  for (const ch of input) {
    if (ch === "<") angle += 1;
    else if (ch === ">") angle -= 1;
    else if (ch === "(") paren += 1;
    else if (ch === ")") paren -= 1;
    else if (ch === "[") bracket += 1;
    else if (ch === "]") bracket -= 1;
    if (ch === "," && angle === 0 && paren === 0 && bracket === 0) {
      if (current.trim()) parts.push(current.trim());
      current = "";
    } else {
      current += ch;
    }
  }
  if (current.trim()) parts.push(current.trim());
  return parts;
}

/** Finds the index of the matching closing delimiter, skipping Rust comments and string literals. */
function findMatchingDelimiter(text: string, openIndex: number, openChar: string, closeChar: string): number {
  let depth = 0;
  let i = openIndex;
  while (i < text.length) {
    const ch = text[i];
    const next = text[i + 1];
    if (ch === "/" && next === "/") {
      const end = text.indexOf("\n", i + 2);
      i = end === -1 ? text.length : end + 1;
      continue;
    }
    if (ch === "/" && next === "*") {
      const end = text.indexOf("*/", i + 2);
      i = end === -1 ? text.length : end + 2;
      continue;
    }
    if (ch === '"') {
      i += 1;
      while (i < text.length) {
        if (text[i] === "\\") {
          i += 2;
          continue;
        }
        if (text[i] === '"') {
          i += 1;
          break;
        }
        i += 1;
      }
      continue;
    }
    if (ch === "r" && (next === "#" || next === '"')) {
      let hashes = 0;
      let j = i + 1;
      while (text[j] === "#") {
        hashes += 1;
        j += 1;
      }
      if (text[j] === '"') {
        const closing = `"${"#".repeat(hashes)}`;
        const end = text.indexOf(closing, j + 1);
        i = end === -1 ? text.length : end + closing.length;
        continue;
      }
    }
    if (ch === openChar) {
      depth += 1;
    } else if (ch === closeChar) {
      depth -= 1;
      if (depth === 0) return i;
    }
    i += 1;
  }
  return -1;
}

function parseAiConfigGeneric(rawType: string): AiConfigContract {
  const marker = rawType.indexOf("AiInvocationConfig");
  const open = marker === -1 ? -1 : rawType.indexOf("<", marker);
  if (open === -1) {
    return { modelOptional: false, reasoningOptional: true };
  }
  const close = findMatchingDelimiter(rawType, open, "<", ">");
  if (close === -1) {
    return { modelOptional: false, reasoningOptional: true };
  }
  const generics = splitTopLevel(rawType.slice(open + 1, close));
  const modelType = generics[0];
  const reasoningType = generics[1];
  return {
    modelOptional: modelType ? isOptionType(modelType) : false,
    reasoningOptional: reasoningType ? isOptionType(reasoningType) : true,
  };
}

function parseRustCommands(srcDir: string): {
  commands: Map<string, RustCommand>;
  duplicates: string[];
  commandFiles: Set<string>;
} {
  const commands = new Map<string, RustCommand>();
  const duplicates: string[] = [];
  const commandFiles = new Set<string>();
  const attrPattern = /^[ \t]*#\[tauri::command(?:\(([^)]*)\))?\]/gm;

  for (const file of rustSourceFiles(srcDir)) {
    const rel = toPosixRelative(file);
    const src = readFileSync(file, "utf8");
    attrPattern.lastIndex = 0;
    let match: RegExpExecArray | null;
    while ((match = attrPattern.exec(src)) !== null) {
      const attrArgs = match[1] ?? "";
      const renameSnake = /rename_all\s*=\s*"snake_case"/.test(attrArgs);
      const rest = src.slice(attrPattern.lastIndex);
      const fnMatch = rest.match(
        /^(?:\s*(?:#\[[\s\S]*?\]|\/\/[^\n]*|\/\*[\s\S]*?\*\/))*\s*(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?fn\s+([a-zA-Z0-9_]+)\s*(?:<[^>]*>)?\s*\(/,
      );
      if (!fnMatch?.[1]) {
        throw new Error(`Could not parse #[tauri::command] function signature in ${rel}`);
      }
      const fnName = fnMatch[1];
      const parenStart = attrPattern.lastIndex + fnMatch[0].length - 1;
      const parenEnd = findMatchingDelimiter(src, parenStart, "(", ")");
      if (parenEnd === -1) {
        throw new Error(`Unclosed parameter list for command ${fnName} in ${rel}`);
      }

      const params: RustParam[] = [];
      let isRawRequest = false;
      const rawHeaders = new Set<string>();
      let aiConfig: AiConfigContract | null = null;

      for (const entry of splitTopLevel(src.slice(parenStart + 1, parenEnd))) {
        const cleaned = entry
          .replace(/\/\*[\s\S]*?\*\//g, "")
          .replace(/\/\/[^\n]*/g, "")
          .replace(/#\[[^\]]*\]/g, "")
          .trim();
        const colon = cleaned.indexOf(":");
        if (colon === -1) continue;
        const rustName = cleaned.slice(0, colon).trim().replace(/^mut\s+/, "").replace(/^r#/, "");
        const rawType = cleaned.slice(colon + 1).trim();

        if (/^(?:tauri::)?(?:State|AppHandle|Window|WebviewWindow|Webview)(?:\s*<|$)/.test(rawType)) {
          continue;
        }
        if (/^(?:tauri::)?(?:ipc::)?Request(?:\s*<|$)/.test(rawType)) {
          isRawRequest = true;
          continue;
        }

        const jsName = renameSnake ? rustName : snakeToCamel(rustName);
        if (jsName === "config" && /\bAiInvocationConfig\b/.test(rawType)) {
          aiConfig = parseAiConfigGeneric(rawType);
        }
        params.push({
          rustName,
          jsName,
          optional: isOptionType(rawType),
          rawType,
        });
      }

      if (isRawRequest) {
        const bodyOpen = src.indexOf("{", parenEnd + 1);
        const bodyClose = bodyOpen === -1 ? -1 : findMatchingDelimiter(src, bodyOpen, "{", "}");
        if (bodyOpen === -1 || bodyClose === -1) {
          throw new Error(`Could not locate body for raw request command ${fnName} in ${rel}`);
        }
        const body = src.slice(bodyOpen, bodyClose + 1);
        const headerPattern = /header_text\s*\(\s*&\w+\s*,\s*"([^"]+)"\s*\)|\.headers\(\)\s*\.get\(\s*"([^"]+)"\s*\)/g;
        for (const headerMatch of body.matchAll(headerPattern)) {
          const headerName = headerMatch[1] ?? headerMatch[2];
          if (headerName) rawHeaders.add(headerName.toLowerCase());
        }
      }

      commandFiles.add(rel);
      if (commands.has(fnName)) {
        duplicates.push(`${fnName} (${commands.get(fnName)?.file}, ${rel})`);
      }
      commands.set(fnName, {
        name: fnName,
        file: rel,
        params,
        isRawRequest,
        rawHeaders,
        aiConfig,
      });
    }
  }

  return { commands, duplicates, commandFiles };
}

function parseAiInvocationConfig(rustFile: string): Set<string> {
  const src = readFileSync(resolve(root, rustFile), "utf8");
  const structMatch = src.match(/\bstruct\s+AiInvocationConfig\b[^{]*\{/);
  if (!structMatch || structMatch.index === undefined) {
    throw new Error(`Could not find struct AiInvocationConfig in ${rustFile}`);
  }
  const open = structMatch.index + structMatch[0].length - 1;
  const close = findMatchingDelimiter(src, open, "{", "}");
  if (close === -1) {
    throw new Error(`Unclosed struct AiInvocationConfig in ${rustFile}`);
  }
  const fields = new Set<string>();
  const body = src.slice(open + 1, close);
  for (const entry of splitTopLevel(body)) {
    const cleaned = entry
      .replace(/\/\*[\s\S]*?\*\//g, "")
      .replace(/\/\/[^\n]*/g, "")
      .replace(/#\[[^\]]*\]/g, "")
      .trim();
    const colon = cleaned.indexOf(":");
    if (colon === -1) continue;
    const rawName = cleaned.slice(0, colon).trim().replace(/^pub(?:\([^)]*\))?\s+/, "").replace(/^r#/, "");
    if (rawName) fields.add(snakeToCamel(rawName));
  }
  return fields;
}

/** Names inside the `generate_handler![...]` blocks of one Rust file. */
function registeredCommands(rustFile: string): Set<string> {
  const text = readFileSync(resolve(root, rustFile), "utf8");
  const names = new Set<string>();
  for (const block of text.matchAll(/generate_handler!\s*\[([\s\S]*?)\n\s*\]/g)) {
    const body = (block[1] ?? "")
      .replace(/\/\/.*$/gm, "")
      .replace(/#\[[^\]]*\]/g, "");
    for (const entry of body.split(",")) {
      const name = entry.trim().split("::").pop();
      if (name) names.add(name);
    }
  }
  return names;
}

function unwrapExpr(expr: ts.Expression): ts.Expression {
  let current = expr;
  while (
    ts.isParenthesizedExpression(current)
    || ts.isAsExpression(current)
    || ts.isSatisfiesExpression(current)
    || ts.isNonNullExpression(current)
  ) {
    current = current.expression;
  }
  return current;
}

function extractPropertyName(name: ts.PropertyName): string | null {
  if (ts.isIdentifier(name) || ts.isStringLiteral(name)) return name.text;
  return null;
}

function mergeBranchSpecs(left: ArgSpec, right: ArgSpec, fallbackText: string): ArgSpec {
  if (left.kind === "unknown" || right.kind === "unknown" || left.kind === "raw" || right.kind === "raw") {
    return { kind: "unknown", text: fallbackText };
  }
  const required = new Set([...left.required].filter((key) => right.required.has(key)));
  const possible = new Set([...left.possible, ...right.possible]);
  return { kind: "object", required, possible };
}

function extractArgSpec(expr: ts.Expression | undefined, sf: ts.SourceFile): ArgSpec {
  if (!expr) return { kind: "none", required: new Set(), possible: new Set() };
  const target = unwrapExpr(expr);
  if (ts.isIdentifier(target) && target.text === "undefined") {
    return { kind: "none", required: new Set(), possible: new Set() };
  }
  if (ts.isConditionalExpression(target)) {
    return mergeBranchSpecs(
      extractArgSpec(target.whenTrue, sf),
      extractArgSpec(target.whenFalse, sf),
      target.getText(sf),
    );
  }
  if (ts.isNewExpression(target) && ts.isIdentifier(target.expression) && target.expression.text === "Uint8Array") {
    return { kind: "raw" };
  }
  if (ts.isObjectLiteralExpression(target)) {
    const required = new Set<string>();
    const possible = new Set<string>();
    for (const prop of target.properties) {
      if (ts.isPropertyAssignment(prop) || ts.isShorthandPropertyAssignment(prop)) {
        const name = extractPropertyName(prop.name);
        if (name === null) return { kind: "unknown", text: target.getText(sf) };
        required.add(name);
        possible.add(name);
      } else if (ts.isSpreadAssignment(prop)) {
        const spreadTarget = unwrapExpr(prop.expression);
        if (!ts.isConditionalExpression(spreadTarget)) {
          return { kind: "unknown", text: target.getText(sf) };
        }
        const sub = extractArgSpec(spreadTarget, sf);
        if (sub.kind !== "object" && sub.kind !== "none") {
          return { kind: "unknown", text: target.getText(sf) };
        }
        for (const key of sub.required) required.add(key);
        for (const key of sub.possible) possible.add(key);
      } else {
        return { kind: "unknown", text: target.getText(sf) };
      }
    }
    return { kind: "object", required, possible };
  }
  return { kind: "unknown", text: target.getText(sf) };
}

function extractRawHeadersSpec(optionsExpr: ts.Expression | undefined, sf: ts.SourceFile): RawHeadersSpec {
  if (!optionsExpr) return { kind: "known", keys: new Set() };
  const target = unwrapExpr(optionsExpr);
  if (!ts.isObjectLiteralExpression(target)) {
    return { kind: "unknown", text: target.getText(sf) };
  }
  const headersProp = target.properties.find(
    (prop): prop is ts.PropertyAssignment =>
      ts.isPropertyAssignment(prop) && extractPropertyName(prop.name) === "headers",
  );
  if (!headersProp) return { kind: "known", keys: new Set() };
  const headersObj = unwrapExpr(headersProp.initializer);
  if (!ts.isObjectLiteralExpression(headersObj)) {
    return { kind: "unknown", text: headersObj.getText(sf) };
  }
  const keys = new Set<string>();
  for (const prop of headersObj.properties) {
    if (!ts.isPropertyAssignment(prop) && !ts.isShorthandPropertyAssignment(prop)) {
      return { kind: "unknown", text: headersObj.getText(sf) };
    }
    const name = extractPropertyName(prop.name);
    if (name === null) return { kind: "unknown", text: headersObj.getText(sf) };
    keys.add(name.toLowerCase());
  }
  return { kind: "known", keys };
}

function isInsideAllowedWrapper(node: ts.Node, allowedWrappers: ReadonlySet<string> | undefined): boolean {
  if (!allowedWrappers) return false;
  let current: ts.Node | undefined = node.parent;
  while (current) {
    if (ts.isFunctionDeclaration(current) && current.name && allowedWrappers.has(current.name.text)) {
      return true;
    }
    if (
      ts.isVariableDeclaration(current)
      && ts.isIdentifier(current.name)
      && current.initializer
      && (ts.isArrowFunction(current.initializer) || ts.isFunctionExpression(current.initializer))
      && allowedWrappers.has(current.name.text)
    ) {
      return true;
    }
    current = current.parent;
  }
  return false;
}

function extractInvokeCalls(
  files: string[],
  extraByFile: Readonly<Record<string, readonly string[]>> = {},
): { calls: InvokeCall[]; dynamic: string[] } {
  const calls: InvokeCall[] = [];
  const dynamic: string[] = [];

  for (const file of files) {
    const rel = toPosixRelative(file);
    const text = readFileSync(file, "utf8");
    const scriptKind = file.endsWith(".tsx") ? ts.ScriptKind.TSX : ts.ScriptKind.TS;
    const sf = ts.createSourceFile(file, text, ts.ScriptTarget.Latest, true, scriptKind);
    const invokerNames = new Set(["invoke", "invokeWithPolicy", "invokeAi", ...(extraByFile[rel] ?? [])]);
    const allowedWrappers = ALLOWED_DYNAMIC_WRAPPERS[rel];

    const visit = (node: ts.Node) => {
      if (ts.isCallExpression(node) && ts.isIdentifier(node.expression) && invokerNames.has(node.expression.text)) {
        const callee = node.expression.text;
        const firstArg = node.arguments[0] ? unwrapExpr(node.arguments[0]) : undefined;
        const line = sf.getLineAndCharacterOfPosition(node.getStart(sf)).line + 1;
        if (firstArg && ts.isStringLiteral(firstArg)) {
          const argsSpec = extractArgSpec(node.arguments[1], sf);
          const optionsIndex = callee === "invokeWithPolicy" ? 3 : 2;
          const rawHeadersSpec = argsSpec.kind === "raw"
            ? extractRawHeadersSpec(node.arguments[optionsIndex], sf)
            : null;
          calls.push({
            command: firstArg.text,
            callee,
            file: rel,
            line,
            argsSpec,
            rawHeadersSpec,
          });
        } else if (!isInsideAllowedWrapper(node, allowedWrappers)) {
          dynamic.push(`${rel}:${line}: ${callee}(${firstArg?.getText(sf) ?? ""})`);
        }
      }
      ts.forEachChild(node, visit);
    };
    visit(sf);
  }

  return { calls, dynamic };
}

function extractAiConfigCommands(tsFile: string): Set<string> {
  const fullPath = resolve(root, tsFile);
  const sf = ts.createSourceFile(fullPath, readFileSync(fullPath, "utf8"), ts.ScriptTarget.Latest, true, ts.ScriptKind.TS);
  const commands = new Set<string>();
  const visit = (node: ts.Node) => {
    if (ts.isTypeAliasDeclaration(node) && node.name.text === "AiConfigCommand" && ts.isUnionTypeNode(node.type)) {
      for (const member of node.type.types) {
        if (ts.isLiteralTypeNode(member) && ts.isStringLiteral(member.literal)) {
          commands.add(member.literal.text);
        }
      }
    }
    ts.forEachChild(node, visit);
  };
  visit(sf);
  return commands;
}

function findMissingRegistered(calls: InvokeCall[], registered: Set<string>): string[] {
  const seen = new Set<string>();
  const missing: string[] = [];
  for (const call of calls) {
    if (call.command.startsWith("plugin:") || registered.has(call.command)) continue;
    const key = `${call.command} (${call.file}:${call.line})`;
    if (!seen.has(key)) {
      seen.add(key);
      missing.push(key);
    }
  }
  return missing;
}

function findUnusedRegistered(calls: InvokeCall[], registered: Set<string>): string[] {
  const invoked = new Set(calls.map((call) => call.command));
  return [...registered].filter((name) => !invoked.has(name)).sort();
}

function findCommandDefinitionMismatches(
  rustCommands: Map<string, RustCommand>,
  allRegistered: Set<string>,
): { unregistered: string[]; undefinedCommands: string[] } {
  const unregistered = [...rustCommands.keys()].filter((name) => !allRegistered.has(name)).sort();
  const undefinedCommands = [...allRegistered].filter((name) => !rustCommands.has(name)).sort();
  return { unregistered, undefinedCommands };
}

function validateAiConfigCommands(
  aiConfigCommands: Set<string>,
  rustCommands: Map<string, RustCommand>,
  desktopRegistered: Set<string>,
): string[] {
  const rustAiCommands = new Set(
    [...rustCommands.values()]
      .filter((cmd) => cmd.aiConfig !== null && desktopRegistered.has(cmd.name))
      .map((cmd) => cmd.name),
  );
  const errors: string[] = [];
  for (const name of aiConfigCommands) {
    if (!rustAiCommands.has(name)) {
      errors.push(`AiConfigCommand includes "${name}", which is not a registered Rust command taking AiInvocationConfig`);
    }
  }
  for (const name of rustAiCommands) {
    if (!aiConfigCommands.has(name)) {
      errors.push(`Rust command "${name}" takes AiInvocationConfig but is missing from AiConfigCommand`);
    }
  }
  return errors;
}

function validateCallArguments(
  calls: InvokeCall[],
  rustCommands: Map<string, RustCommand>,
  aiConfigFields: Set<string>,
  aiConfigCommands: Set<string>,
): string[] {
  const errors: string[] = [];

  for (const call of calls) {
    if (call.command.startsWith("plugin:")) continue;
    const rust = rustCommands.get(call.command);
    if (!rust) continue;
    const loc = `${call.file}:${call.line} ${call.callee}("${call.command}")`;

    if (call.argsSpec.kind === "unknown") {
      errors.push(`${loc} uses uninspectable arguments: ${call.argsSpec.text}`);
      continue;
    }

    if (rust.isRawRequest) {
      if (call.argsSpec.kind !== "raw") {
        errors.push(`${loc} must send a Uint8Array body for raw ipc::Request command`);
        continue;
      }
      if (!call.rawHeadersSpec || call.rawHeadersSpec.kind === "unknown") {
        errors.push(`${loc} uses uninspectable headers for raw ipc::Request command`);
        continue;
      }
      for (const sent of call.rawHeadersSpec.keys) {
        if (!rust.rawHeaders.has(sent)) {
          errors.push(`${loc} sends header "${sent}" not read by ${rust.file} (${[...rust.rawHeaders].sort().join(", ")})`);
        }
      }
      for (const required of rust.rawHeaders) {
        if (!call.rawHeadersSpec.keys.has(required)) {
          errors.push(`${loc} omits required header "${required}" read by ${rust.file}`);
        }
      }
      continue;
    }

    if (call.argsSpec.kind === "raw") {
      errors.push(`${loc} sends a raw Uint8Array body to non-raw command (${rust.file})`);
      continue;
    }

    const acceptedTopLevel = new Set(rust.params.map((param) => param.jsName));
    const requiredTopLevel = new Set(rust.params.filter((param) => !param.optional).map((param) => param.jsName));

    if (call.callee === "invokeAi") {
      if (!aiConfigCommands.has(call.command) || !rust.aiConfig) {
        errors.push(`${loc} uses invokeAi on a command that does not accept AiInvocationConfig`);
        continue;
      }
      const remainingRequired = new Set<string>();
      const remainingPossible = new Set<string>();
      for (const key of call.argsSpec.possible) {
        if (!aiConfigFields.has(key)) remainingPossible.add(key);
      }
      for (const key of call.argsSpec.required) {
        if (!aiConfigFields.has(key)) remainingRequired.add(key);
      }
      // `invokeAi` synthesizes `config` from the flat AiInvocationConfig keys.
      remainingRequired.add("config");
      remainingPossible.add("config");

      if (!call.argsSpec.required.has("provider")) {
        errors.push(`${loc} omits required AiInvocationConfig field "provider"`);
      }
      if (!rust.aiConfig.modelOptional && !call.argsSpec.required.has("model")) {
        errors.push(`${loc} omits required AiInvocationConfig field "model"`);
      }
      if (!rust.aiConfig.reasoningOptional && !call.argsSpec.required.has("reasoning")) {
        errors.push(`${loc} omits required AiInvocationConfig field "reasoning"`);
      }
      for (const key of remainingPossible) {
        if (!acceptedTopLevel.has(key)) {
          errors.push(`${loc} sends unknown argument key "${key}" (Rust accepts: ${[...acceptedTopLevel].sort().join(", ") || "none"})`);
        }
      }
      for (const key of requiredTopLevel) {
        if (!remainingRequired.has(key)) {
          errors.push(`${loc} omits required argument "${key}" required by ${rust.file}`);
        }
      }
      continue;
    }

    if (rust.aiConfig) {
      errors.push(`${loc} calls AiInvocationConfig command without invokeAi`);
      continue;
    }

    for (const key of call.argsSpec.possible) {
      if (!acceptedTopLevel.has(key)) {
        errors.push(`${loc} sends unknown argument key "${key}" (Rust accepts: ${[...acceptedTopLevel].sort().join(", ") || "none"})`);
      }
    }
    for (const key of requiredTopLevel) {
      if (!call.argsSpec.required.has(key)) {
        errors.push(`${loc} omits required argument "${key}" required by ${rust.file}`);
      }
    }
  }

  return errors;
}

describe("native command contract", () => {
  const rust = parseRustCommands(resolve(root, "src-tauri/src"));
  const aiConfigFields = parseAiInvocationConfig("src-tauri/src/commands/ai.rs");
  const aiConfigCommands = extractAiConfigCommands("src/aiRequests.ts");

  const desktop = extractInvokeCalls(sourceFiles(resolve(root, "src")), {
    "src/data/client.ts": ["read", "complete"],
  });
  const desktopRegistered = registeredCommands("src-tauri/src/commands/desktop.rs");

  const mobile = extractInvokeCalls(sourceFiles(resolve(root, "apps/mobile")));
  const mobileRegistered = registeredCommands("src-tauri/src/mobile.rs");

  it("maintains an exact bijection between defined, registered, and invoked desktop commands", () => {
    expect(desktopRegistered.size).toBeGreaterThan(450);
    expect(mobileRegistered.size).toBeGreaterThan(20);
    expect(rust.duplicates).toEqual([]);
    expect(rust.commands.size).toBe(desktopRegistered.size + mobileRegistered.size);

    const allRegistered = new Set([...desktopRegistered, ...mobileRegistered]);
    expect(findCommandDefinitionMismatches(rust.commands, allRegistered)).toEqual({
      unregistered: [],
      undefinedCommands: [],
    });

    expect(findMissingRegistered(desktop.calls, desktopRegistered)).toEqual([]);
    expect(findUnusedRegistered(desktop.calls, desktopRegistered)).toEqual([]);
    expect(desktop.dynamic).toEqual([]);
  });

  it("maintains an exact bijection between registered and invoked mobile commands", () => {
    expect(findMissingRegistered(mobile.calls, mobileRegistered)).toEqual([]);
    expect(findUnusedRegistered(mobile.calls, mobileRegistered)).toEqual([]);
    expect(mobile.dynamic).toEqual([]);
  });

  it("registers every correspondence command by its own literal name", () => {
    const byCommand = new Map(desktop.calls.map((call) => [call.command, call.file]));
    expect(CORRESPONDENCE_COMMANDS).toHaveLength(34);
    for (const name of CORRESPONDENCE_COMMANDS) {
      expect(byCommand.get(name), `invoked: ${name}`).toBe("src/correspondence.ts");
      expect(desktopRegistered.has(name), `registered: ${name}`).toBe(true);
    }
    expect(byCommand.has("correspondence_request")).toBe(false);
    expect(desktopRegistered.has("correspondence_request")).toBe(false);
  });

  it("keeps AiConfigCommand aligned with Rust commands taking AiInvocationConfig", () => {
    expect(aiConfigFields).toEqual(new Set(["provider", "model", "endpoint", "customEndpointId", "reasoning", "control"]));
    expect(aiConfigCommands.size).toBeGreaterThan(10);
    expect(validateAiConfigCommands(aiConfigCommands, rust.commands, desktopRegistered)).toEqual([]);
  });

  it("matches every desktop and mobile invoke call's argument keys and requiredness to Rust", () => {
    expect(validateCallArguments(desktop.calls, rust.commands, aiConfigFields, aiConfigCommands)).toEqual([]);
    expect(validateCallArguments(mobile.calls, rust.commands, aiConfigFields, aiConfigCommands)).toEqual([]);
  });

  it("detects missing, dead, mistyped, raw-header, AI-config, and uninspectable invoke bugs", () => {
    const syntheticRust = new Map<string, RustCommand>([
      ["sample_cmd", {
        name: "sample_cmd",
        file: "src-tauri/src/commands/sample.rs",
        params: [
          { rustName: "include_inline_oauth", jsName: "includeInlineOauth", optional: false, rawType: "bool" },
          { rustName: "note", jsName: "note", optional: true, rawType: "Option<String>" },
        ],
        isRawRequest: false,
        rawHeaders: new Set(),
        aiConfig: null,
      }],
      ["ai_cmd", {
        name: "ai_cmd",
        file: "src-tauri/src/commands/ai.rs",
        params: [
          { rustName: "note_id", jsName: "noteId", optional: false, rawType: "String" },
          { rustName: "config", jsName: "config", optional: false, rawType: "AiInvocationConfig<String, ai::Reasoning>" },
        ],
        isRawRequest: false,
        rawHeaders: new Set(),
        aiConfig: { modelOptional: false, reasoningOptional: false },
      }],
      ["raw_cmd", {
        name: "raw_cmd",
        file: "src-tauri/src/commands/notes.rs",
        params: [],
        isRawRequest: true,
        rawHeaders: new Set(["x-note-id", "x-file-name"]),
        aiConfig: null,
      }],
    ]);
    const syntheticAiFields = new Set(["provider", "model", "endpoint", "customEndpointId", "reasoning", "control"]);
    const syntheticAiCommands = new Set(["ai_cmd"]);

    // 1. Unregistered invoked command
    expect(findMissingRegistered([{
      command: "list_thraeds",
      callee: "read",
      file: "src/data/client.ts",
      line: 1,
      argsSpec: { kind: "none", required: new Set(), possible: new Set() },
      rawHeadersSpec: null,
    }], desktopRegistered)).toEqual(["list_thraeds (src/data/client.ts:1)"]);

    // 2. Dead registered command
    expect(findUnusedRegistered([], new Set(["unused_cmd"]))).toEqual(["unused_cmd"]);

    // 3. Unknown/typo argument key
    expect(validateCallArguments([{
      command: "sample_cmd",
      callee: "complete",
      file: "src/data/client.ts",
      line: 10,
      argsSpec: { kind: "object", required: new Set(["includeInlineOAuth"]), possible: new Set(["includeInlineOAuth"]) },
      rawHeadersSpec: null,
    }], syntheticRust, syntheticAiFields, syntheticAiCommands)).toEqual([
      expect.stringContaining('unknown argument key "includeInlineOAuth"'),
      expect.stringContaining('omits required argument "includeInlineOauth"'),
    ]);

    // 4. Missing required argument
    expect(validateCallArguments([{
      command: "sample_cmd",
      callee: "complete",
      file: "src/data/client.ts",
      line: 11,
      argsSpec: { kind: "none", required: new Set(), possible: new Set() },
      rawHeadersSpec: null,
    }], syntheticRust, syntheticAiFields, syntheticAiCommands)).toEqual([
      expect.stringContaining('omits required argument "includeInlineOauth"'),
    ]);

    // 5. Optional argument omitted passes
    expect(validateCallArguments([{
      command: "sample_cmd",
      callee: "complete",
      file: "src/data/client.ts",
      line: 12,
      argsSpec: { kind: "object", required: new Set(["includeInlineOauth"]), possible: new Set(["includeInlineOauth"]) },
      rawHeadersSpec: null,
    }], syntheticRust, syntheticAiFields, syntheticAiCommands)).toEqual([]);

    // 6. invokeAi missing required AiInvocationConfig field and sending unknown key
    expect(validateCallArguments([{
      command: "ai_cmd",
      callee: "invokeAi",
      file: "src/data/client.ts",
      line: 13,
      argsSpec: {
        kind: "object",
        required: new Set(["noteId", "provider", "model", "bogus"]),
        possible: new Set(["noteId", "provider", "model", "bogus"]),
      },
      rawHeadersSpec: null,
    }], syntheticRust, syntheticAiFields, syntheticAiCommands)).toEqual([
      expect.stringContaining('omits required AiInvocationConfig field "reasoning"'),
      expect.stringContaining('unknown argument key "bogus"'),
    ]);

    // 7. Raw ipc::Request command given JSON object or missing required header
    expect(validateCallArguments([
      {
        command: "raw_cmd",
        callee: "invokeWithPolicy",
        file: "src/data/client.ts",
        line: 14,
        argsSpec: { kind: "object", required: new Set(), possible: new Set() },
        rawHeadersSpec: null,
      },
      {
        command: "raw_cmd",
        callee: "invokeWithPolicy",
        file: "src/data/client.ts",
        line: 15,
        argsSpec: { kind: "raw" },
        rawHeadersSpec: { kind: "known", keys: new Set(["x-note-id"]) },
      },
    ], syntheticRust, syntheticAiFields, syntheticAiCommands)).toEqual([
      expect.stringContaining("must send a Uint8Array body"),
      expect.stringContaining('omits required header "x-file-name"'),
    ]);

    // 8. Opaque spread or variable argument expression
    expect(validateCallArguments([{
      command: "sample_cmd",
      callee: "complete",
      file: "src/data/client.ts",
      line: 16,
      argsSpec: { kind: "unknown", text: "request" },
      rawHeadersSpec: null,
    }], syntheticRust, syntheticAiFields, syntheticAiCommands)).toEqual([
      expect.stringContaining("uses uninspectable arguments: request"),
    ]);
  });
});
