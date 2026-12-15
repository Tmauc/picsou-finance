import { useQuery } from "@tanstack/react-query"
import { useInvalidatingMutation } from "@/hooks/use-invalidating-mutation"
import type {
  SwileConnectRequest,
  SwileImportRequest,
  SwileStartRequest,
  SwileVerifyRequest,
} from "@/types/api"
import { swileApi } from "./api"

export const swileKeys = {
  all: ["swile"] as const,
  status: () => ["swile", "status"] as const,
}

export function useSwileStatus() {
  return useQuery({
    queryKey: swileKeys.status(),
    queryFn: swileApi.getStatus,
  })
}

export function useConnectSwile() {
  return useInvalidatingMutation({
    mutationFn: (data: SwileConnectRequest) => swileApi.connect(data),
    invalidates: [swileKeys.all, ["accounts"], ["budget"]],
    awaitRefresh: true,
  })
}

export function useStartSwileLogin() {
  return useInvalidatingMutation({
    mutationFn: (data: SwileStartRequest) => swileApi.startLogin(data),
    invalidates: [swileKeys.all, ["accounts"], ["budget"]],
    awaitRefresh: true,
  })
}

export function useVerifySwileLogin() {
  return useInvalidatingMutation({
    mutationFn: (data: SwileVerifyRequest) => swileApi.verifyLogin(data),
    invalidates: [swileKeys.all, ["accounts"], ["budget"]],
    awaitRefresh: true,
  })
}

export function useSyncSwile() {
  return useInvalidatingMutation({
    mutationFn: () => swileApi.sync(),
    invalidates: [swileKeys.all, ["accounts"], ["budget"]],
    awaitRefresh: true,
  })
}

export function useImportSwile() {
  return useInvalidatingMutation({
    mutationFn: (data: SwileImportRequest) => swileApi.importOperations(data),
    invalidates: [swileKeys.all, ["accounts"], ["budget"]],
    awaitRefresh: true,
  })
}

export function useDisconnectSwile() {
  return useInvalidatingMutation({
    mutationFn: (deleteAccount: boolean) => swileApi.disconnect(deleteAccount),
    invalidates: [swileKeys.all, ["accounts"], ["budget"]],
    awaitRefresh: true,
  })
}
