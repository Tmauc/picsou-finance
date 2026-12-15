import { api } from "@/lib/api-client"
import type {
  SwileConnectRequest,
  SwileImportRequest,
  SwileStartRequest,
  SwileStartResponse,
  SwileStatusResponse,
  SwileSyncResponse,
  SwileVerifyRequest,
} from "@/types/api"

export const swileApi = {
  getStatus: () =>
    api.get<SwileStatusResponse>("/swile/status").then((r) => r.data),
  connect: (data: SwileConnectRequest) =>
    api.post<SwileSyncResponse>("/swile/connect", data).then((r) => r.data),
  startLogin: (data: SwileStartRequest) =>
    api
      .post<SwileStartResponse>("/swile/connect/start", data)
      .then((r) => r.data),
  verifyLogin: (data: SwileVerifyRequest) =>
    api
      .post<SwileSyncResponse>("/swile/connect/verify", data)
      .then((r) => r.data),
  sync: () => api.post<SwileSyncResponse>("/swile/sync").then((r) => r.data),
  importOperations: (data: SwileImportRequest) =>
    api.post<SwileSyncResponse>("/swile/import", data).then((r) => r.data),
  disconnect: (deleteAccount = false) =>
    api.delete("/swile/connection", {
      params: { deleteAccount },
    }),
}
