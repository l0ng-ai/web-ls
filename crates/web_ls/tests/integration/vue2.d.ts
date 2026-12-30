export interface Vue { $emit(event: string, ...args: any[]): this; $listeners: Record<string, Function>; $props: Record<string, any> }
type Computed<C> = { [K in keyof C]: C[K] extends (...args: any) => infer R ? R : never };
export interface VueConstructor<V extends Vue = Vue> {
  new (): V;
  extend<D, M, C>(options: { data?: () => D; methods?: M; computed?: C; props?: any; components?: any; filters?: { [name: string]: Function } } & ThisType<D & M & Computed<C> & V>): VueConstructor<D & M & Computed<C> & V>;
  filter(name: string, filter: Function): Function;
}
declare const Vue: VueConstructor;
export default Vue;
