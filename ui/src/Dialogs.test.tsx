// @vitest-environment jsdom
import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import "./i18n";
import { AddDialog, RemoveDialog } from "./Dialogs";

beforeAll(() => {
  // jsdom has no modal dialog support.
  HTMLDialogElement.prototype.showModal ??= function (this: HTMLDialogElement) { this.open = true; };
  HTMLDialogElement.prototype.close ??= function (this: HTMLDialogElement) { this.open = false; };
});
afterEach(cleanup);

const SAVE = String.raw`D:\Downloads`;
const MAGNET ="magnet:?xt=urn:btih:d016d558f3b9944505ae2a2ea87ec12749f3add9&dn=x";

describe("AddDialog", () => {
  const setup = () => {
    const onAdd = vi.fn().mockResolvedValue("id");
    const onClose = vi.fn();
    render(<AddDialog defaultSavePath={SAVE} onAdd={onAdd} onClose={onClose} />);
    return { onAdd, onClose, submit: screen.getByRole("button", { name: "Add" }) };
  };

  it("blocks an empty magnet", () => {
    const { submit } = setup();
    expect((submit as HTMLButtonElement).disabled).toBe(true);
  });

  it("rejects non-magnet text with a hint without calling the backend", async () => {
    const { onAdd, submit } = setup();
    await userEvent.type(screen.getByLabelText("Magnet link or info-hash"), "https://example.org/x.torrent");
    await userEvent.click(submit);
    expect(onAdd).not.toHaveBeenCalled();
    expect(screen.getByText(/does not look like a magnet link/)).toBeTruthy();
  });

  it("sends a magnet with default options", async () => {
    const { onAdd, onClose, submit } = setup();
    await userEvent.type(screen.getByLabelText("Magnet link or info-hash"), MAGNET);
    await userEvent.click(submit);
    expect(onAdd).toHaveBeenCalledWith({
      source: { magnet: MAGNET },
      opts: { savePath: SAVE, paused: false, files: null, useExistingFiles: false },
    });
    expect(onClose).toHaveBeenCalled();
  });

  it("shows the translated backend error and keeps the dialog open", async () => {
    const { onAdd, onClose, submit } = setup();
    onAdd.mockRejectedValue({ code: "storage.disk_full", params: {}, detail: "os error 112" });
    await userEvent.type(screen.getByLabelText("Magnet link or info-hash"), MAGNET);
    await userEvent.click(submit);
    expect(screen.getByRole("alert").textContent).toContain("The disk is full.");
    expect(onClose).not.toHaveBeenCalled();
  });
});

describe("RemoveDialog", () => {
  it("does not delete files unless asked", async () => {
    const onRemove = vi.fn().mockResolvedValue(undefined);
    render(<RemoveDialog name="debian.iso" onRemove={onRemove} onClose={() => {}} />);
    const box = screen.getByLabelText(/^Also delete downloaded files/);
    expect((box as HTMLInputElement).checked).toBe(false);
    await userEvent.click(screen.getByRole("button", { name: "Remove" }));
    expect(onRemove).toHaveBeenLastCalledWith(false);
    await userEvent.click(box);
    await userEvent.click(screen.getByRole("button", { name: "Remove" }));
    expect(onRemove).toHaveBeenLastCalledWith(true);
  });
});
