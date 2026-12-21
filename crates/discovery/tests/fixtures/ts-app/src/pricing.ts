import { readFileSync } from "node:fs";
import { clamp, roundCents } from "./lib";

export class PricingError extends Error {}

/** Parses a quantity typed by a customer. */
export function parseQuantity(text: string): number {
  const quantity = parseInt(text, 10);
  if (Number.isNaN(quantity)) {
    throw new PricingError(`not a quantity: ${text}`);
  }
  return clamp(quantity, 0, 1000);
}

export function total(unitPrice: number, quantity: number, taxRate = 0.2): number {
  return roundCents(unitPrice * quantity * (1 + taxRate));
}

export function loadPrices(path: string): Record<string, number> {
  return JSON.parse(readFileSync(path, "utf8"));
}

export class Cart extends BaseModel {
  private lines: Array<[number, number]> = [];

  add(unitPrice: number, quantity: number): void {
    this.lines.push([unitPrice, quantity]);
  }

  get total(): number {
    return this.lines.reduce((sum, [price, quantity]) => sum + total(price, quantity), 0);
  }
}
