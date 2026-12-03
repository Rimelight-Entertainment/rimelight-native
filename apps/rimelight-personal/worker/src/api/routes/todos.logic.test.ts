import { describe, expect, it } from "vite-plus/test";
import { planNewTodo, planTodoPost } from "./todos.logic";

describe("planTodoPost (todos POST)", () => {
  it("creates a todo when there is no action", () => {
    expect(planTodoPost({ title: "Buy milk" })).toEqual({ kind: "create" });
  });

  it("routes batchComplete to a batch over the ids, de-duplicated", () => {
    expect(planTodoPost({ action: "batchComplete", ids: ["a", "b", "a", ""] })).toEqual({
      kind: "batch",
      action: "batchComplete",
      ids: ["a", "b"],
    });
  });

  it("routes batchDelete to a batch", () => {
    expect(planTodoPost({ action: "batchDelete", ids: ["x"] })).toEqual({
      kind: "batch",
      action: "batchDelete",
      ids: ["x"],
    });
  });

  it("rejects a batch with no ids instead of creating a blank todo", () => {
    expect(planTodoPost({ action: "batchDelete" })).toEqual({ kind: "invalid", error: "Missing ids" });
    expect(planTodoPost({ action: "batchComplete", ids: [] })).toEqual({
      kind: "invalid",
      error: "Missing ids",
    });
  });

  it("rejects an unknown action", () => {
    expect(planTodoPost({ action: "nuke", ids: ["a"] })).toEqual({
      kind: "invalid",
      error: "Unknown action",
    });
  });
});

describe("planNewTodo (todos POST create)", () => {
  it("applies the defaults for category, priority and recurrence", () => {
    expect(planNewTodo({ title: " Call " })).toEqual({
      ok: true,
      title: "Call",
      category: "General",
      priority: "medium",
      dueDate: null,
      isRecurring: false,
      recurringInterval: null,
    });
  });

  it("passes a due date and a recurring interval through", () => {
    const plan = planNewTodo({
      title: "Rent",
      dueDate: "2026-12-03",
      isRecurring: true,
      recurringInterval: "monthly",
    });
    expect(plan).toMatchObject({ ok: true, isRecurring: true, recurringInterval: "monthly" });
    expect(plan.ok && plan.dueDate?.toISOString()).toBe("2026-12-03T00:00:00.000Z");
  });

  it("accepts each recurring interval", () => {
    for (const interval of ["daily", "weekly", "monthly"]) {
      expect(planNewTodo({ title: "x", isRecurring: true, recurringInterval: interval })).toMatchObject({
        ok: true,
        recurringInterval: interval,
      });
    }
  });

  it("treats an empty or null recurring interval as none", () => {
    expect(planNewTodo({ title: "x", recurringInterval: "" })).toMatchObject({
      ok: true,
      recurringInterval: null,
    });
    expect(planNewTodo({ title: "x", recurringInterval: null })).toMatchObject({
      ok: true,
      recurringInterval: null,
    });
  });

  it("rejects a non-boolean isRecurring", () => {
    expect(planNewTodo({ title: "x", isRecurring: "yes" })).toEqual({
      ok: false,
      error: "isRecurring must be a boolean",
    });
  });

  it("rejects an interval other than daily, weekly or monthly", () => {
    expect(planNewTodo({ title: "x", isRecurring: true, recurringInterval: "yearly" })).toEqual({
      ok: false,
      error: "Invalid recurringInterval",
    });
  });

  it("requires a title", () => {
    expect(planNewTodo({})).toEqual({ ok: false, error: "Missing title" });
    expect(planNewTodo({ title: "   " })).toEqual({ ok: false, error: "Missing title" });
  });

  it("rejects an invalid due date", () => {
    expect(planNewTodo({ title: "x", dueDate: "not-a-date" })).toEqual({
      ok: false,
      error: "Invalid dueDate",
    });
  });
});
