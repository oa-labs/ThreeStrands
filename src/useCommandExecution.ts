import { nextUndoOrder } from "./undoOrder";
import { useCallback, useMemo, useRef, useState } from "react";
import {
  accountCommand,
  commands,
  showAllAccountsCommand,
  splitInboxCommand,
  undoResult,
  type Command,
  type CommandContext,
  type CommandResult,
} from "./commands";
import type { Account, SplitInbox } from "./domain";
import type { MutationTemplate } from "./threadMutations";
import type { Notice } from "./useNotice";
import { errorMessage } from "./errors";
import { useShortcutHandler } from "./useShortcutHandler";

type UndoEntry = { command: Command; result: CommandResult; order: number };

export function useCommandUndo(setNotice: (notice: Notice | null) => void) {
  const lastUndo = useRef<UndoEntry | null>(null);
  const latestOrder = useRef(0);
  const inFlight = useRef(new Set<CommandResult>());
  const [lastUndoOrder, setLastUndoOrder] = useState(0);
  const [canUndoAction, setCanUndoAction] = useState(false);
  const [canUndoArchive, setCanUndoArchive] = useState(false);

  const attemptUndo = useCallback(async (entry: UndoEntry) => {
    const { command, result, order } = entry;
    if (!command.undo || inFlight.current.has(result)) return;
    inFlight.current.add(result);
    if (lastUndo.current?.result === result) {
      lastUndo.current = null;
      setCanUndoAction(false);
      setCanUndoArchive(false);
    }
    setNotice(null);
    try {
      await command.undo(result);
    } catch {
      // Keep the undo available for a retry, unless a newer action has been
      // remembered meanwhile: that one stays the global target.
      if (lastUndo.current === null && latestOrder.current === order) {
        lastUndo.current = entry;
        setCanUndoAction(true);
        setCanUndoArchive(result.undoKind === "archive");
      }
      setNotice({ message: "Undo could not be saved", undo: () => { void attemptUndo(entry); } });
    } finally {
      inFlight.current.delete(result);
    }
  }, [setNotice]);

  const undoLastAction = useCallback(async () => {
    const pending = lastUndo.current;
    if (pending) await attemptUndo(pending);
  }, [attemptUndo]);

  const rememberUndo = useCallback((command: Command, result: CommandResult, showNotice = true) => {
    const order = nextUndoOrder();
    const entry = { command, result, order };
    lastUndo.current = entry;
    latestOrder.current = order;
    setLastUndoOrder(order);
    setCanUndoAction(true);
    setCanUndoArchive(result.undoKind === "archive");
    // A still-visible task toast refers to its own action, even after another
    // action becomes the global Undo target.
    const undoThisAction = () => { void attemptUndo(entry); };
    if (showNotice) setNotice({ message: result.message ?? command.title, undo: undoThisAction, ...(result.action ? { action: result.action } : {}) });
    return undoThisAction;
  }, [setNotice, attemptUndo]);
  return { canUndoAction, canUndoArchive, undoLastAction, rememberUndo, lastUndoOrder };
}

type Options = {
  context: CommandContext;
  accounts: Account[];
  accountSplitInboxes: Pick<SplitInbox, "id" | "name">[];
  checkedIds: Set<string>;
  mutateIds: (ids: string[], template: MutationTemplate) => Promise<CommandResult>;
  rememberUndo: (command: Command, result: CommandResult) => void;
  setNotice: (notice: Notice | null) => void;
};

export function useCommandExecution({ context, accounts, accountSplitInboxes, checkedIds, mutateIds, rememberUndo, setNotice }: Options) {
  const executeCommand = useCallback(async <Result extends CommandResult>(command: Command<Result>) => {
    try {
      const result = await command.run(context);
      if (command.undo && result.undoAction) rememberUndo(command, result);
      return result;
    } catch (error) {
      setNotice({ message: errorMessage(error) });
      return undefined;
    }
  }, [context, rememberUndo, setNotice]);
  const executeById = useCallback((id: string) => {
    const command = commands.find((candidate) => candidate.id === id);
    if (command?.enabled(context)) void executeCommand(command);
  }, [context, executeCommand]);
  const accountCommands = useMemo<Command[]>(
    () =>
      accounts.length > 1
        ? [showAllAccountsCommand(), ...accounts.map((account, index) => accountCommand(account.email, index))]
        : [],
    [accounts],
  );
  const splitInboxCommands = useMemo<Command[]>(
    () => accountSplitInboxes.map((splitInbox) => splitInboxCommand(splitInbox)),
    [accountSplitInboxes],
  );
  const paletteExtraCommands = useMemo<Command[]>(
    () => [...accountCommands, ...splitInboxCommands],
    [accountCommands, splitInboxCommands],
  );
  useShortcutHandler(context, (command) => { void executeCommand(command); }, paletteExtraCommands);

  const runOnSelection = useCallback((title: string, template: MutationTemplate) => {
    void executeCommand({
      id: "selection.batch",
      title,
      keys: [],
      group: "Triage",
      enabled: () => true,
      run: () => mutateIds([...checkedIds], template),
      undo: undoResult,
    });
  }, [checkedIds, executeCommand, mutateIds]);

  return { executeCommand, executeById, paletteExtraCommands, runOnSelection };
}
