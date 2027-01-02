// The parts of Vue's types that components use, for tests.
export interface Ref<T = any> { value: T; readonly __ref: true }
export declare function ref<T>(value: T): Ref<T>;
export declare function computed<T>(getter: () => T): Ref<T>;
export type ShallowUnwrapRef<T> = { [K in keyof T]: T[K] extends Ref<infer V> ? V : T[K] };
export interface VNode { type: unknown }
export interface VNodeProps { key?: PropertyKey }
export interface AllowedComponentProps { class?: unknown; style?: unknown }
export interface ComponentCustomProps {}
export type ObjectEmitsOptions = Record<string, ((...args: any[]) => any) | null>;
export type EmitsOptions = ObjectEmitsOptions | string[];
export type ShortEmitsToObject<E> = E extends Record<string, any[]> ? { [K in keyof E]: (...args: E[K]) => any } : E;
export type EmitsToProps<T extends EmitsOptions> = {
  [K in string & keyof T as `on${Capitalize<K>}`]?: T[K] extends (...args: infer P) => any ? (...args: P) => any : never;
};
export type Slot = (...args: any[]) => unknown[];
export type ComponentPublicInstance<P = {}, B = {}, D = {}, C = {}, M = {}, E extends EmitsOptions = {}, PublicProps = P> = {
  $props: { [K in keyof P]: P[K] } & PublicProps;
  $slots: Readonly<{ [name: string]: Slot | undefined }>;
  $emit: (event: keyof E, ...args: any[]) => void;
  $attrs: Record<string, unknown>;
} & { [K in keyof P]: P[K] } & B;
type PropValue<O> = O extends { type: () => infer T } ? T : O extends () => infer T ? T : any;
type Required<O> = { [K in keyof O]: O[K] extends { required: true } ? K : never }[keyof O];
export type ExtractPublicPropTypes<O> = { [K in Required<O>]: PropValue<O[K]> } & { [K in Exclude<keyof O, Required<O>>]?: PropValue<O[K]> };
type Data<P, D, M> = P & D & M;
export declare function defineComponent<P, D, M>(options: {
  name?: string;
  props?: { [K in keyof P]: () => P[K] };
  components?: Record<string, unknown>;
  data?(): D;
  methods?: M & ThisType<Data<P, D, M>>;
}): new (...args: any[]) => ComponentPublicInstance<P, D & M>;
export interface NativeElements {
  div: { id?: string; class?: any; onClick?: (event: { clientX: number }) => void };
  p: { id?: string };
  input: { disabled?: boolean | "true" | "false"; value?: any };
  button: { onClick?: (event: { clientX: number }) => void };
}
export interface GlobalComponents { KeepAlive: new () => { $props: { max?: number }; $slots: { default: () => any } } }
export type ShallowRef<T = any> = Ref<T>;
export declare function useTemplateRef<T = unknown, Keys extends string = string>(key: Keys): Readonly<ShallowRef<T | null>>;
export interface PropOptions<T = any> { type?: PropType<T> | null; required?: boolean; default?: unknown; validator?(value: unknown): boolean }
export type PropType<T> = { new (...args: any[]): T & {} } | { (): T };
type ComponentObjectPropsOptions<P = Record<string, unknown>> = { [K in keyof P]: PropOptions<P[K]> | PropType<P[K]> | null };
export type ComponentPropsOptions<P = Record<string, unknown>> = ComponentObjectPropsOptions<P> | string[];
declare global {
  function defineProps<T>(): Readonly<T>;
  function defineProps<const T extends string>(names: T[]): { [K in T]?: any };
  function defineProps<T extends ComponentObjectPropsOptions>(options: T): Readonly<ExtractPublicPropTypes<T>>;
  function withDefaults<T, D>(props: T, defaults: D): Omit<T, keyof D> & { [K in keyof T & keyof D]-?: NonNullable<T[K]> };
  function defineEmits<T>(): T;
  function defineEmits(names: string[]): (event: string, ...args: any[]) => void;
  function defineModel<T>(options: { default: (() => T) | (T extends string | number | boolean ? T : never) }): Ref<T>;
  function defineModel<T>(name?: string, options?: object): Ref<T | undefined>;
  function defineExpose(exposed: object): void;
  function defineSlots<T>(): T;
}
