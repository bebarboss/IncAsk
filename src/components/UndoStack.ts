/** In-memory undo / redo stack for document edits (v2). */

export interface UndoEntry {
  label: string;
  undo: () => void | Promise<void>;
  redo: () => void | Promise<void>;
}

export class UndoStack {
  private undoList: UndoEntry[] = [];
  private redoList: UndoEntry[] = [];
  private subs = new Set<() => void>();

  subscribe(fn: () => void): () => void {
    this.subs.add(fn);
    return () => this.subs.delete(fn);
  }

  private notify() {
    this.subs.forEach((f) => f());
  }

  push(entry: UndoEntry) {
    this.undoList.push(entry);
    this.redoList = [];
    this.notify();
  }

  async undo(): Promise<boolean> {
    const e = this.undoList.pop();
    if (!e) return false;
    await e.undo();
    this.redoList.push(e);
    this.notify();
    return true;
  }

  async redo(): Promise<boolean> {
    const e = this.redoList.pop();
    if (!e) return false;
    await e.redo();
    this.undoList.push(e);
    this.notify();
    return true;
  }

  clear() {
    this.undoList = [];
    this.redoList = [];
    this.notify();
  }

  get canUndo() {
    return this.undoList.length > 0;
  }

  get canRedo() {
    return this.redoList.length > 0;
  }

  get size() {
    return this.undoList.length;
  }

  get undoLabel() {
    return this.undoList[this.undoList.length - 1]?.label ?? "";
  }

  get redoLabel() {
    return this.redoList[this.redoList.length - 1]?.label ?? "";
  }
}

/** Shared document undo stack (top bar + model/report edits). */
export const docUndo = new UndoStack();