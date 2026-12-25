import { handleApiResponse, jsonBody, makeRequest } from './apiCore';
import type { McpSecretNamesResponse } from '../../../shared/types';

/** Shared MCP keys: the server only ever sends their names back. */
export const listMcpSecretNames = async (): Promise<string[]> =>
  (await handleApiResponse<McpSecretNamesResponse>(await makeRequest('/api/mcp-secrets'))).names;

export const saveMcpSecret = async (name: string, value: string): Promise<void> => {
  await handleApiResponse<null>(
    await makeRequest(`/api/mcp-secrets/${encodeURIComponent(name)}`, {
      method: 'PUT',
      body: jsonBody({ value }),
    }),
  );
};

export const removeMcpSecret = async (name: string): Promise<void> => {
  await handleApiResponse<null>(
    await makeRequest(`/api/mcp-secrets/${encodeURIComponent(name)}`, { method: 'DELETE' }),
  );
};
