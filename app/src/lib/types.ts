// TypeScript bindings are generated from Rust by ts-rs.
// Do not edit `generated/` or re-declare API types here: change the Rust
// struct and run `node scripts/gen_types.mjs`.
export type * from "./generated/index";

/** Client-side description of a service-scoped autoselect run (not sent to Rust). */
export interface AutoScope {
  /** Target group id, `custom:<id>` or an app profile key. */
  id: string;
  label: string;
  targets: string[];
  domains: string[];
  /** Where the “Profile” action returns after composing an app strategy. */
  returnTab?: "services" | "apps";
}
