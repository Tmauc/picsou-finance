import "@testing-library/jest-dom/vitest"
import { beforeAll, beforeEach, describe, expect, it, vi } from "vitest"
import { fireEvent, render, screen, waitFor } from "@testing-library/react"
import type { SwileStatusResponse } from "@/types/api"
import { SwileTab } from "./SwileTab"

beforeAll(() => {
  Object.defineProperty(window, "matchMedia", {
    configurable: true,
    writable: true,
    value: (query: string) => ({
      matches: false,
      media: query,
      onchange: null,
      addEventListener: () => {},
      removeEventListener: () => {},
      addListener: () => {},
      removeListener: () => {},
      dispatchEvent: () => false,
    }),
  })
})

const mocks = vi.hoisted(() => ({
  status: {
    connected: false,
    excludeFromNetWorth: true,
    transactionCount: 0,
    hasStoredToken: false,
    wallets: [],
  } as SwileStatusResponse,
  connectMutateAsync: vi.fn(),
  startMutateAsync: vi.fn(),
  verifyMutateAsync: vi.fn(),
  syncMutateAsync: vi.fn(),
  importMutateAsync: vi.fn(),
  disconnectMutateAsync: vi.fn(),
}))

vi.mock("react-i18next", () => ({
  useTranslation: () => ({
    t: (key: string, opts?: Record<string, unknown>) =>
      opts && "imported" in opts
        ? `${key}:${String(opts.imported)}:${String(opts.skipped)}`
        : opts && "count" in opts
          ? `${key}:${String(opts.count)}`
          : key,
  }),
}))

vi.mock("sonner", () => ({
  toast: { success: vi.fn(), error: vi.fn() },
}))

vi.mock("@/features/swile/hooks", () => ({
  useSwileStatus: () => ({
    data: mocks.status,
    isLoading: false,
    isError: false,
    refetch: vi.fn(),
  }),
  useConnectSwile: () => ({
    mutateAsync: mocks.connectMutateAsync,
    isPending: false,
  }),
  useStartSwileLogin: () => ({
    mutateAsync: mocks.startMutateAsync,
    isPending: false,
  }),
  useVerifySwileLogin: () => ({
    mutateAsync: mocks.verifyMutateAsync,
    isPending: false,
  }),
  useSyncSwile: () => ({
    mutateAsync: mocks.syncMutateAsync,
    isPending: false,
  }),
  useImportSwile: () => ({
    mutateAsync: mocks.importMutateAsync,
    isPending: false,
  }),
  useDisconnectSwile: () => ({
    mutateAsync: mocks.disconnectMutateAsync,
    isPending: false,
  }),
}))

vi.mock("@/components/shared/CurrencyDisplay", () => ({
  CurrencyDisplay: ({ value }: { value: number }) => <span>{value} EUR</span>,
}))

describe("SwileTab", () => {
  beforeEach(() => {
    mocks.status = {
      connected: false,
      excludeFromNetWorth: true,
      transactionCount: 0,
      hasStoredToken: false,
      wallets: [],
    }
    mocks.connectMutateAsync.mockReset().mockResolvedValue({
      imported: 3,
      skippedDuplicates: 0,
      totalParsed: 3,
      status: mocks.status,
    })
    mocks.syncMutateAsync.mockReset().mockResolvedValue({
      imported: 1,
      skippedDuplicates: 2,
      totalParsed: 3,
      status: mocks.status,
    })
    mocks.importMutateAsync.mockReset().mockResolvedValue({
      imported: 2,
      skippedDuplicates: 1,
      totalParsed: 3,
      status: mocks.status,
    })
    mocks.disconnectMutateAsync.mockReset().mockResolvedValue(undefined)
  })

  it("lists the wallets, and points out the ones that expire soon", () => {
    vi.useFakeTimers({ toFake: ["Date"], now: new Date("2026-12-15T12:00:00") })
    mocks.status = {
      ...mocks.status,
      connected: true,
      wallets: [
        {
          id: "w-meal",
          kind: "meal_voucher",
          balanceEur: 910.32,
          currency: "EUR",
          dailyAvailableEur: 25,
          expireOn: "2027-02-28",
        },
        {
          id: "w-gift",
          label: "Noël 2026",
          kind: "gift",
          giftType: "christmas",
          balanceEur: 75,
          currency: "EUR",
          expireOn: "2027-01-31",
        },
      ],
    }
    render(<SwileTab />)
    vi.useRealTimers()

    const [meal, gift] = screen.getAllByRole("listitem")
    expect(meal).toHaveTextContent("sync.swile.wallets.mealVoucher")
    expect(meal).toHaveTextContent("910.32 EUR")
    expect(meal).toHaveTextContent("25 EUR")
    expect(gift).toHaveTextContent("Noël 2026")
    expect(gift).not.toHaveTextContent("25 EUR")
    const badge = (tile: HTMLElement) => tile.querySelector("[data-slot=badge]")
    expect(badge(meal)).toHaveAttribute("data-variant", "secondary")
    expect(badge(gift)).toHaveAttribute("data-variant", "destructive")
  })

  it("shows no wallet before a sync has read them", () => {
    mocks.status = { ...mocks.status, connected: true, wallets: [] }
    render(<SwileTab />)
    expect(screen.queryByText("sync.swile.wallets.title")).not.toBeInTheDocument()
  })

  it("renders budget-only badge and connects via Bearer session token", async () => {
    render(<SwileTab />)

    expect(screen.getByText("sync.swile.budgetOnlyBadge")).toBeInTheDocument()
    const connectBtn = screen.getByRole("button", {
      name: "sync.swile.connectAction",
    })
    expect(connectBtn).toBeDisabled()

    fireEvent.change(screen.getByLabelText("sync.swile.tokenLabel"), {
      target: { value: "Bearer synthetic-token-123" },
    })
    expect(connectBtn).not.toBeDisabled()
    fireEvent.click(connectBtn)

    await waitFor(() =>
      expect(mocks.connectMutateAsync).toHaveBeenCalledWith({
        token: "Bearer synthetic-token-123",
      })
    )
  })

  it("asks for the e-mailed code only once Swile requires it, then verifies it", async () => {
    mocks.startMutateAsync.mockReset().mockResolvedValue({
      status: "otp_required",
      challengeId: "challenge-1",
      message: "sent",
    })
    mocks.verifyMutateAsync.mockReset().mockResolvedValue({
      imported: 3,
      skippedDuplicates: 0,
      totalParsed: 3,
      status: mocks.status,
    })
    render(<SwileTab />)

    const credTab = screen.getByRole("tab", {
      name: "sync.swile.tabCredentials",
    })
    fireEvent.mouseDown(credTab)
    fireEvent.click(credTab)
    expect(
      screen.queryByLabelText("sync.swile.otpLabel")
    ).not.toBeInTheDocument()

    fireEvent.change(screen.getByLabelText("sync.swile.emailLabel"), {
      target: { value: "alice@example.com" },
    })
    fireEvent.change(screen.getByLabelText("sync.swile.passwordLabel"), {
      target: { value: "secret-pass" },
    })
    fireEvent.click(
      screen.getByRole("button", { name: "sync.swile.continueAction" })
    )

    const code = await screen.findByLabelText("sync.swile.otpLabel")
    expect(code).toHaveFocus()
    expect(code).toHaveAttribute("autocomplete", "one-time-code")
    expect(screen.getByText("sync.swile.codeSent")).toBeInTheDocument()
    expect(mocks.startMutateAsync).toHaveBeenCalledWith({
      email: "alice@example.com",
      password: "secret-pass",
    })

    const verify = screen.getByRole("button", {
      name: "sync.swile.verifyAction",
    })
    expect(verify).toBeDisabled()
    fireEvent.change(code, { target: { value: "654321" } })
    fireEvent.click(verify)
    await waitFor(() =>
      expect(mocks.verifyMutateAsync).toHaveBeenCalledWith({
        challengeId: "challenge-1",
        otpCode: "654321",
      })
    )
    // Connected: the form is back on its first step, without the password.
    expect(
      await screen.findByLabelText("sync.swile.passwordLabel")
    ).toHaveValue("")
  })

  it("goes back to the credentials from the code step", async () => {
    mocks.startMutateAsync.mockReset().mockResolvedValue({
      status: "otp_required",
      challengeId: "challenge-1",
      message: "sent",
    })
    render(<SwileTab />)
    const credTab = screen.getByRole("tab", {
      name: "sync.swile.tabCredentials",
    })
    fireEvent.mouseDown(credTab)
    fireEvent.click(credTab)
    fireEvent.change(screen.getByLabelText("sync.swile.emailLabel"), {
      target: { value: "alice@example.com" },
    })
    fireEvent.change(screen.getByLabelText("sync.swile.passwordLabel"), {
      target: { value: "secret-pass" },
    })
    fireEvent.click(
      screen.getByRole("button", { name: "sync.swile.continueAction" })
    )
    await screen.findByLabelText("sync.swile.otpLabel")
    fireEvent.click(screen.getByRole("button", { name: "common.back" }))
    expect(screen.getByLabelText("sync.swile.emailLabel")).toHaveValue(
      "alice@example.com"
    )
  })

  it("keeps the code step after a refused code and sends a new code on demand", async () => {
    mocks.startMutateAsync
      .mockReset()
      .mockResolvedValueOnce({
        status: "otp_required",
        challengeId: "challenge-1",
        message: "sent",
      })
      .mockResolvedValueOnce({
        status: "otp_required",
        challengeId: "challenge-2",
        message: "sent",
      })
    mocks.verifyMutateAsync
      .mockReset()
      .mockRejectedValueOnce(new Error("refused"))
      .mockResolvedValueOnce({
        imported: 1,
        skippedDuplicates: 0,
        totalParsed: 1,
        status: mocks.status,
      })
    render(<SwileTab />)
    const credTab = screen.getByRole("tab", {
      name: "sync.swile.tabCredentials",
    })
    fireEvent.mouseDown(credTab)
    fireEvent.click(credTab)
    fireEvent.change(screen.getByLabelText("sync.swile.emailLabel"), {
      target: { value: "alice@example.com" },
    })
    fireEvent.change(screen.getByLabelText("sync.swile.passwordLabel"), {
      target: { value: "secret-pass" },
    })
    fireEvent.click(
      screen.getByRole("button", { name: "sync.swile.continueAction" })
    )

    const code = await screen.findByLabelText("sync.swile.otpLabel")
    const verify = screen.getByRole("button", {
      name: "sync.swile.verifyAction",
    })
    // A code pasted as it reads in the e-mail.
    fireEvent.change(code, { target: { value: " 111 222 " } })
    expect(code).toHaveValue("111222")
    fireEvent.click(verify)
    await waitFor(() => expect(mocks.verifyMutateAsync).toHaveBeenCalledOnce())
    expect(screen.getByLabelText("sync.swile.otpLabel")).toBeInTheDocument()

    fireEvent.click(
      screen.getByRole("button", { name: "sync.swile.resendCode" })
    )
    await waitFor(() => expect(code).toHaveValue(""))
    expect(mocks.startMutateAsync).toHaveBeenLastCalledWith({
      email: "alice@example.com",
      password: "secret-pass",
    })
    fireEvent.change(code, { target: { value: "333444" } })
    fireEvent.click(verify)
    await waitFor(() =>
      expect(mocks.verifyMutateAsync).toHaveBeenLastCalledWith({
        challengeId: "challenge-2",
        otpCode: "333444",
      })
    )
  })

  it("imports pasted CSV operations and displays summary", async () => {
    render(<SwileTab />)

    fireEvent.change(screen.getByLabelText("sync.swile.pasteLabel"), {
      target: { value: "Date;Libellé;Montant\n10/12/2025;Picnic;-14,50" },
    })
    fireEvent.click(
      screen.getByRole("button", { name: "sync.swile.importAction" })
    )

    await waitFor(() =>
      expect(mocks.importMutateAsync).toHaveBeenCalledWith({
        format: "auto",
        content: "Date;Libellé;Montant\n10/12/2025;Picnic;-14,50",
        currentBalance: undefined,
      })
    )
    expect(screen.getByText("sync.swile.importSuccess:2:1")).toBeInTheDocument()
  })

  it("shows sync button and balance when connected with a stored token", async () => {
    mocks.status = {
      connected: true,
      authMode: "TOKEN",
      accountId: 77,
      accountName: "Swile (Titres-restaurant)",
      excludeFromNetWorth: true,
      currentBalance: 183.5,
      transactionCount: 12,
      lastSyncedAt: "2026-12-14T10:00:00Z",
      hasStoredToken: true,
      wallets: [],
    }
    render(<SwileTab />)

    expect(screen.getByText("Swile (Titres-restaurant)")).toBeInTheDocument()
    expect(screen.getByText("183.5 EUR")).toBeInTheDocument()

    fireEvent.click(screen.getByRole("button", { name: "sync.swile.syncNow" }))
    await waitFor(() => expect(mocks.syncMutateAsync).toHaveBeenCalledTimes(1))
  })
})
