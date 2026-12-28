// The parts of Svelte's types that components use, for tests.
declare module "svelte" {
  export interface Snippet<P extends unknown[] = []> { (this: void, ...args: P): { rendered: true } }
  export interface Component<P extends Record<string, any> = {}, X extends Record<string, any> = {}, B extends string = string> {
    (this: void, internals: { $$: true }, props: P): { $on?(type: string): void } & X;
  }
}
declare module "svelte/elements" {
  type Handler<E, T> = ((event: E & { currentTarget: T }) => any) | null;
  interface Attributes<T> { id?: string; class?: any; onclick?: Handler<{ x: number }, T>; "on:click"?: Handler<{ x: number }, T> }
  export interface SvelteHTMLElements { div: Attributes<HTMLDivElement>; p: Attributes<HTMLParagraphElement>; [name: string]: { [name: string]: any } }
}
declare function $state<T>(value: T): T;
declare function $state<T>(): T | undefined;
declare function $derived<T>(value: T): T;
declare function $props(): any;
declare function $bindable<T>(value?: T): T;
