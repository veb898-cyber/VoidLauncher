import { createServer } from 'node:http';
import { sha1 } from './fixtures.mjs';

/**
 * A tiny Modrinth-compatible fixture origin. It is deliberately local-only:
 * the e2e build accepts http://127.0.0.1 for provider metadata and downloads.
 */
export async function startProvider() {
  const files = new Map();
  const versionsById = new Map();
  const updates = new Map();
  const projects = new Map();
  const requests = [];

  const server = createServer(async (request, response) => {
    try {
      const url = new URL(request.url, 'http://127.0.0.1');
      requests.push(`${request.method} ${url.pathname}${url.search}`);
      const sendJson = (status, value) => {
        const body = JSON.stringify(value);
        response.writeHead(status, {
          'content-type': 'application/json',
          'content-length': Buffer.byteLength(body),
        });
        response.end(body);
      };

      if (request.method === 'POST' && url.pathname === '/v2/version_files/update') {
        let body = '';
        for await (const chunk of request) body += chunk;
        const parsed = JSON.parse(body || '{}');
        const result = {};
        for (const hash of parsed.hashes ?? []) {
          result[hash] = updates.get(String(hash).toLowerCase()) ?? null;
        }
        return sendJson(200, result);
      }

      if (request.method === 'GET' && url.pathname.startsWith('/v2/version/')) {
        const id = decodeURIComponent(url.pathname.slice('/v2/version/'.length));
        const version = versionsById.get(id);
        return version ? sendJson(200, version) : sendJson(404, { error: 'version not found' });
      }

      if (request.method === 'GET' && url.pathname === '/v2/projects') {
        const raw = url.searchParams.get('ids') ?? '[]';
        const ids = JSON.parse(raw);
        return sendJson(200, ids.map((id) => projects.get(id)).filter(Boolean));
      }

      if (request.method === 'GET' && url.pathname.startsWith('/v2/project/') && url.pathname.endsWith('/version')) {
        const id = decodeURIComponent(url.pathname.slice('/v2/project/'.length, -'/version'.length));
        return sendJson(200, [...versionsById.values()].filter((version) => version.project_id === id));
      }

      if (request.method === 'GET' && url.pathname.startsWith('/v2/project/')) {
        const id = decodeURIComponent(url.pathname.slice('/v2/project/'.length));
        const project = projects.get(id);
        return project ? sendJson(200, project) : sendJson(404, { error: 'project not found' });
      }

      if (request.method === 'GET' && url.pathname === '/v2/search') {
        const query = (url.searchParams.get('query') ?? '').trim().toLowerCase();
        const hits = [...projects.values()]
          .filter((project) => !query || project.title.toLowerCase().includes(query))
          .map((project) => ({
            slug: project.slug,
            title: project.title,
            description: project.description,
            project_id: project.id,
            author: 'E2E Fixture',
            downloads: project.downloads,
            icon_url: project.icon_url,
            categories: project.categories,
            versions: project.versions,
            project_type: 'mod',
          }));
        return sendJson(200, { hits, offset: 0, limit: 20, total_hits: hits.length });
      }

      if (request.method === 'GET' && url.pathname.startsWith('/files/')) {
        const filename = decodeURIComponent(url.pathname.slice('/files/'.length));
        const bytes = files.get(filename);
        if (!bytes) return sendJson(404, { error: 'file not found' });
        response.writeHead(200, {
          'content-type': 'application/java-archive',
          'content-length': bytes.length,
        });
        return response.end(bytes);
      }

      return sendJson(404, { error: 'not found' });
    } catch (error) {
      response.writeHead(500, { 'content-type': 'text/plain' });
      response.end(String(error?.stack ?? error));
    }
  });

  await new Promise((resolve, reject) => {
    server.once('error', reject);
    server.listen(0, '127.0.0.1', resolve);
  });
  const port = server.address().port;
  // A fixture-setup failure before withApp() must not keep the Node test
  // process alive forever; cleanup still closes the server normally.
  server.unref();
  const origin = `http://127.0.0.1:${port}`;
  const baseUrl = `${origin}/v2`;

  const provider = {
    origin,
    baseUrl,
    requests,
    addFile(filename, bytes) {
      files.set(filename, bytes);
      return {
        filename,
        bytes,
        sha1: sha1(bytes),
        size: bytes.length,
        url: `${origin}/files/${encodeURIComponent(filename)}`,
      };
    },
    version({ id, projectId, name, versionNumber, file, dependencies = [], sha1Override, sizeOverride }) {
      const version = {
        id,
        project_id: projectId,
        name,
        version_number: versionNumber,
        game_versions: ['1.21.1'],
        loaders: ['fabric'],
        files: [{
          hashes: { sha1: sha1Override ?? file.sha1 },
          url: file.url,
          filename: file.filename,
          primary: true,
          size: sizeOverride ?? file.size,
        }],
        dependencies,
        date_published: '2026-12-05T00:00:00Z',
        downloads: 0,
        version_type: 'release',
      };
      versionsById.set(id, version);
      if (!projects.has(projectId)) {
        projects.set(projectId, {
          slug: projectId,
          title: name,
          description: `${name} E2E fixture`,
          body: null,
          id: projectId,
          downloads: 0,
          icon_url: null,
          categories: [],
          game_versions: ['1.21.1'],
          loaders: ['fabric'],
          versions: [],
        });
      }
      projects.get(projectId).versions.push(id);
      return version;
    },
    setUpdate(oldHash, version) {
      updates.set(oldHash.toLowerCase(), version);
    },
    setProjectBody(projectId, body) {
      const project = projects.get(projectId);
      if (project) project.body = body;
    },
    close() {
      return new Promise((resolve) => {
        server.close(resolve);
        // Active keep-alive/download sockets must not delay cleanup after a
        // failed scenario.
        server.closeAllConnections();
      });
    },
  };

  return provider;
}
