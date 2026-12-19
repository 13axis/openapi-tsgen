// Prototype type surface for `openapi-react`, consuming the precomputed `Routes`
// map emitted by openapi-tsgen. Same call-site API as openapi-react-query
// (method, path, init?, options?), but every lookup is an indexed access on
// `Routes[M][P]`: no iteration over all paths, no status/media-type filtering.
import type {
  QueryKey,
  UseMutationOptions,
  UseMutationResult,
  UseQueryOptions,
  UseQueryResult,
} from "@tanstack/react-query";

type Get<T, K extends PropertyKey> = T extends { [k in K]: infer V } ? V : never;

type QueryOpts<D, E, S> = Omit<UseQueryOptions<D, E, S, QueryKey>, "queryKey" | "queryFn">;

type QueryArgs<Rt, D, E, S> =
  Get<Rt, "initRequired"> extends true
    ? [init: Get<Rt, "init">, options?: QueryOpts<D, E, S>]
    : [init?: Get<Rt, "init">, options?: QueryOpts<D, E, S>];

export interface QueryClient<R> {
  useQuery<
    M extends keyof R,
    P extends keyof R[M],
    S = Get<R[M][P], "data">,
  >(
    method: M,
    path: P,
    ...args: QueryArgs<R[M][P], Get<R[M][P], "data">, Get<R[M][P], "error">, S>
  ): UseQueryResult<S, Get<R[M][P], "error">>;

  useMutation<M extends keyof R, P extends keyof R[M]>(
    method: M,
    path: P,
    options?: Omit<
      UseMutationOptions<Get<R[M][P], "data">, Get<R[M][P], "error">, Get<R[M][P], "init">>,
      "mutationKey" | "mutationFn"
    >,
  ): UseMutationResult<Get<R[M][P], "data">, Get<R[M][P], "error">, Get<R[M][P], "init">>;
}

export declare function createQueryClient<R>(): QueryClient<R>;
