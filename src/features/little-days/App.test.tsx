import { beforeEach, expect, it, vi } from "vitest";
import { render, screen, within, fireEvent } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import App from "./App";
import { emptyWorkspace } from "./domain/model";
import { loadWorkspace, saveWorkspace, STORAGE_KEY } from "./storage/workspace";

beforeEach(() => {
  localStorage.clear();
  Object.defineProperty(window, "matchMedia", {
    writable: true,
    value: vi.fn().mockImplementation(() => ({
      matches: false,
      addEventListener() {},
      removeEventListener() {},
    })),
  });
});
async function createChild() {
  fireEvent.change(screen.getByLabelText("Child’s name"), {
    target: { value: "Test baby" },
  });
  fireEvent.change(screen.getByLabelText("Birthday"), {
    target: { value: "2026-01-01" },
  });
  fireEvent.click(screen.getByRole("button", { name: "Add child" }));
}
it("creates a real family and preserves a saved record across remount", async () => {
  const app = render(<App />);
  expect(screen.queryByText(/Milo/)).not.toBeInTheDocument();
  await createChild();
  fireEvent.click(screen.getByRole("button", { name: "＋ Add a record" }));
  fireEvent.change(screen.getByLabelText(/Amount/), {
    target: { value: "120" },
  });
  fireEvent.click(screen.getByRole("button", { name: "Save record" }));
  expect(loadWorkspace().data.records[0].values.amount).toBe(120);
  app.unmount();
  render(<App />);
  expect(
    screen.getAllByRole("option", { name: /^Test baby ·/ })[0],
  ).toBeInTheDocument();
  expect(screen.getByText("120 mL")).toBeInTheDocument();
});
it("restores a running timer and finishes it only once", async () => {
  const app = render(<App />);
  await createChild();
  fireEvent.click(screen.getByRole("button", { name: "＋ Add a record" }));
  fireEvent.click(
    screen.getByRole("button", { name: "Start live feeding timer" }),
  );
  expect(loadWorkspace().data.session?.type).toBe("feed");
  app.unmount();
  render(<App />);
  expect(screen.getByText("Timer running")).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "Pause" }));
  expect(loadWorkspace().data.session?.started).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: "Finish & save" }));
  expect(loadWorkspace().data.session).toBeNull();
  expect(loadWorkspace().data.records).toHaveLength(1);
});
it("keeps input and reports a failed storage write", async () => {
  render(<App />);
  await createChild();
  const write = vi
    .spyOn(Storage.prototype, "setItem")
    .mockImplementation(() => {
      throw new DOMException("full", "QuotaExceededError");
    });
  fireEvent.click(screen.getByRole("button", { name: "＋ Add a record" }));
  fireEvent.change(screen.getByLabelText(/Amount/), {
    target: { value: "90" },
  });
  fireEvent.click(screen.getByRole("button", { name: "Save record" }));
  expect(screen.getAllByRole("alert")[0]).toHaveTextContent("Could not save");
  expect(screen.getByLabelText(/Amount/)).toHaveValue(90);
  expect(loadWorkspace().data.records).toHaveLength(0);
  write.mockRestore();
});
it("adds custom fields and supplies through the real forms", async () => {
  const user = userEvent.setup();
  render(<App />);
  await createChild();
  await user.click(
    screen.getAllByRole("button", { name: "Record types", exact: true })[0],
  );
  await user.click(screen.getByRole("button", { name: /Create record type/ }));
  const dialog = within(screen.getByRole("dialog"));
  await user.type(dialog.getByLabelText("Record name"), "Outdoor play");
  await user.click(dialog.getByRole("button", { name: "＋ Counter" }));
  await user.click(
    dialog.getByRole("button", { name: "Create record type", exact: true }),
  );
  expect(loadWorkspace().data.types.at(-1)?.fields).toHaveLength(2);
  await user.click(screen.getByRole("button", { name: "Close dialog" }));
  await user.click(
    screen.getAllByRole("button", { name: "Supplies", exact: true })[0],
  );
  await user.click(within(screen.getByRole("dialog", { name: "Supplies" })).getAllByRole("button", { name: "Add supply", exact: true })[0]);
  const supply = within(screen.getByRole("dialog"));
  await user.type(supply.getByLabelText("Supply name"), "Wet wipes");
  fireEvent.change(supply.getByLabelText("Quantity in stock"), {
    target: { value: "4" },
  });
  await user.click(supply.getByRole("button", { name: "Save supply" }));
  await user.click(screen.getByRole("button", { name: "Use 1" }));
  expect(loadWorkspace().data.supplies[0].stock).toBe(3);
});
it("does not overwrite unreadable stored data on startup", () => {
  localStorage.setItem(STORAGE_KEY, "{broken");
  render(<App />);
  expect(screen.getAllByRole("alert")[0]).toHaveTextContent(
    "could not be opened",
  );
  expect(localStorage.getItem(STORAGE_KEY)).toBe("{broken");
});

it("keeps a timer with its original child and supports delete with Undo", async () => {
  const user = userEvent.setup();
  render(<App />);
  await createChild();
  const firstChild = loadWorkspace().data.child;
  await user.click(screen.getByRole("button", { name: "＋ Add a record" }));
  await user.click(
    screen.getByRole("button", { name: "Start live feeding timer" }),
  );
  expect(screen.queryByRole("button", { name: "Add child", exact: true })).not.toBeInTheDocument();
  await user.click(screen.getAllByRole("button", { name: "Profile", exact: true })[0]);
  await user.click(
    within(screen.getByRole("region", { name: "Record management" })).getByRole("button", { name: "Add child", exact: true }),
  );
  const dialog = within(screen.getByRole("dialog"));
  await user.type(dialog.getByLabelText("Child’s name"), "Sibling");
  fireEvent.change(dialog.getByLabelText("Birthday"), {
    target: { value: "2025-01-01" },
  });
  await user.click(dialog.getByRole("button", { name: "Add child" }));
  await user.click(screen.getAllByRole("button", { name: "Records", exact: true })[0]);
  await user.click(screen.getByRole("button", { name: "Finish & save" }));
  expect(loadWorkspace().data.records[0].child).toBe(firstChild);
  expect(screen.getByText("0 records")).toBeInTheDocument();
  fireEvent.change(screen.getAllByLabelText("Child", { exact: true })[0], {
    target: { value: firstChild },
  });
  await user.click(screen.getByRole("button", { name: /^Feeding.*min$/ }));
  await user.click(screen.getByRole("button", { name: "Delete record" }));
  expect(loadWorkspace().data.records).toHaveLength(0);
  await user.click(screen.getByRole("button", { name: "Undo" }));
  expect(loadWorkspace().data.records).toHaveLength(1);
});

it("shows all records in date order and opens forms only after a click", async () => {
  const data = emptyWorkspace();
  data.children = [{ id: "baby", name: "Baby", birthday: "2026-01-01" }];
  data.child = "baby";
  data.records = [
    {
      id: "older",
      child: "baby",
      type: "feed",
      time: "2026-08-01T09:00",
      values: { amount: 80 },
      note: "",
    },
    {
      id: "newer",
      child: "baby",
      type: "feed",
      time: "2026-08-02T10:30",
      values: { amount: 120 },
      note: "",
    },
  ];
  saveWorkspace(data, null);
  const { container } = render(<App />);
  expect(screen.queryByLabelText("When")).not.toBeInTheDocument();
  expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  expect(
    Array.from(container.querySelectorAll(".timeline-day"), (day) =>
      day.getAttribute("aria-label"),
    ),
  ).toEqual(["2026-08-02", "2026-08-01"]);
  expect(screen.getByText("80 mL")).toBeInTheDocument();
  const user = userEvent.setup();
  await user.click(screen.getByRole("button", { name: "＋ Add a record" }));
  const dialog = within(screen.getByRole("dialog"));
  await user.selectOptions(dialog.getByLabelText("Record type"), "sleep");
  expect(dialog.getByLabelText("Record type")).toHaveValue("sleep");
  await user.click(dialog.getByRole("button", { name: "Cancel", exact: true }));
  expect(loadWorkspace().data.records).toHaveLength(2);
});

it("records growth measurements from the ruler and preserves them after reopening", async () => {
  const app = render(<App />);
  await createChild();
  fireEvent.click(screen.getByRole("button", { name: "＋ Add a record" }));
  fireEvent.change(screen.getByLabelText("Record type"), { target: { value: "growth" } });
  expect(screen.getByRole("button", { name: "Save record" })).toBeDisabled();
  fireEvent.change(screen.getByRole("slider", { name: "Height ruler" }), {
    target: { value: "65.4" },
  });
  fireEvent.click(screen.getByRole("button", { name: /Weight.*Not recorded/ }));
  fireEvent.change(screen.getByLabelText("Weightkg"), {
    target: { value: "7.25" },
  });
  fireEvent.click(screen.getByRole("button", { name: "Save record" }));
  expect(loadWorkspace().data.records[0].values).toEqual({
    height: 65.4,
    weight: 7.25,
  });
  app.unmount();
  render(<App />);
  expect(screen.getByText("7.25 kg · 65.4 cm")).toBeInTheDocument();
  fireEvent.click(screen.getByText("7.25 kg · 65.4 cm"));
  expect(screen.getByLabelText("Heightcm")).toHaveValue(65.4);
  fireEvent.click(screen.getByRole("button", { name: /Weight.*7.25 kg/ }));
  expect(screen.getByLabelText("Weightkg")).toHaveValue(7.25);
});

it("saves a single growth measurement in metric units after imperial entry", async () => {
  render(<App />);
  await createChild();
  fireEvent.click(screen.getByRole("button", { name: "＋ Add a record" }));
  fireEvent.change(screen.getByLabelText("Record type"), { target: { value: "growth" } });
  fireEvent.click(screen.getByRole("button", { name: "in", exact: true }));
  fireEvent.change(screen.getByLabelText("Heightin"), {
    target: { value: "20" },
  });
  fireEvent.click(screen.getByRole("button", { name: "cm", exact: true }));
  expect(screen.getByLabelText("Heightcm")).toHaveValue(50.8);
  fireEvent.click(screen.getByRole("button", { name: "Save record" }));
  expect(loadWorkspace().data.records[0].values).toEqual({ height: 50.8 });
});

it("records each diaper change once using flat choices and edits without adding a change", async () => {
  const user = userEvent.setup();
  const app = render(<App />);
  await createChild();
  for (const kind of ["Wet", "Dirty"]) {
    await user.click(screen.getByRole("button", { name: "＋ Add a record" }));
    const dialog = within(screen.getByRole("dialog"));
    await user.selectOptions(dialog.getByLabelText("Record type"), "diaper");
    expect(dialog.getAllByRole("radio")).toHaveLength(4);
    expect(dialog.queryByRole("combobox", { name: "Type", exact: true })).not.toBeInTheDocument();
    expect(dialog.queryByRole("spinbutton")).not.toBeInTheDocument();
    await user.click(dialog.getByRole("button", { name: "Save record" }));
    expect(screen.getByRole("dialog")).toBeInTheDocument();
    await user.click(dialog.getByRole("radio", { name: kind, exact: true }));
    expect(dialog.getByRole("radio", { name: kind, exact: true })).toBeChecked();
    await user.click(dialog.getByRole("button", { name: "Save record" }));
  }
  expect(loadWorkspace().data.records.map((record) => record.values)).toEqual([
    { kind: "Dirty", times: 1 },
    { kind: "Wet", times: 1 },
  ]);
  app.unmount();
  render(<App />);
  await user.click(screen.getByText("Wet · 1 changes"));
  expect(screen.getByRole("radio", { name: "Wet", exact: true })).toBeChecked();
  await user.click(screen.getByRole("radio", { name: "Mixed", exact: true }));
  await user.click(screen.getByRole("button", { name: "Save changes" }));
  const records = loadWorkspace().data.records;
  expect(records).toHaveLength(2);
  expect(records.find((record) => record.values.kind === "Mixed")?.values.times).toBe(1);
});

it("preserves historical diaper counts when changing the type", async () => {
  const data = emptyWorkspace();
  data.children = [{ id: "baby", name: "Baby", birthday: "2026-01-01" }];
  data.child = "baby";
  data.records = [{
    id: "legacy-diaper", child: "baby", type: "diaper",
    time: "2026-08-01T09:00", values: { kind: "Wet", times: 3 }, note: "",
  }];
  saveWorkspace(data, null);
  render(<App />);
  fireEvent.click(screen.getByText("Wet · 3 changes"));
  fireEvent.click(screen.getByRole("radio", { name: "Dry", exact: true }));
  fireEvent.click(screen.getByRole("button", { name: "Save changes" }));
  expect(loadWorkspace().data.records).toHaveLength(1);
  expect(loadWorkspace().data.records[0].values).toEqual({ kind: "Dry", times: 3 });
});
