import { beforeEach, describe, expect, it, vi } from 'vitest';
import { invoke } from '@tauri-apps/api/core';
import { useRoomStore, type RoomStatus } from './roomStore';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }));

const invokeMock = vi.mocked(invoke);

const emptyStatus = {
  role: 'none',
  roomId: null,
  roomName: null,
  tailscale: {
    installed: true,
    service_ok: true,
    logged_in: true,
    version: '1.102.4',
    tailnet: 'tailnet.ts.net',
    login_name: 'qa@example.test',
    self_ip: '127.0.0.1',
    auth_url: null,
  },
  host: null,
  minecraftPort: null,
  bridgePort: 48888,
  endpoint: null,
  hostOnline: false,
  hostInstance: null,
} as unknown as RoomStatus;

describe('room status request coalescing', () => {
  beforeEach(() => {
    useRoomStore.setState({
      status: null,
      invitation: null,
      progress: null,
      busy: false,
      error: null,
      loaded: false,
    });
    invokeMock.mockReset();
  });

  it('never queues overlapping status polls behind a slow Tailscale call', async () => {
    let resolve!: (value: RoomStatus) => void;
    invokeMock.mockImplementation(() => new Promise((done) => {
      resolve = done as (value: RoomStatus) => void;
    }));
    const first = useRoomStore.getState().loadStatus();
    const second = useRoomStore.getState().loadStatus();
    const third = useRoomStore.getState().loadStatus();
    expect(invokeMock).toHaveBeenCalledTimes(1);
    resolve(emptyStatus);
    await Promise.all([first, second, third]);
    expect(useRoomStore.getState().status).toEqual(emptyStatus);
    expect(useRoomStore.getState().loaded).toBe(true);

    invokeMock.mockResolvedValueOnce(emptyStatus);
    await useRoomStore.getState().loadStatus();
    expect(invokeMock).toHaveBeenCalledTimes(2);
  });
});
