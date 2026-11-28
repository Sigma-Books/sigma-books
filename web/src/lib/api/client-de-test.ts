// Faux `fetch` pour les tests des appels de l'API (jamais importé par le code de l'application) :
// la session est servie, puis chaque appel est noté et reçoit la réponse donnée.

import { creerClient, type ClientApi } from './client.ts';

export interface Appel {
	methode: string;
	chemin: string;
	corps: unknown;
}

export const json = (corps: unknown, status = 200): Response =>
	new Response(JSON.stringify(corps), {
		status,
		headers: { 'content-type': 'application/json' }
	});

export function client(reponse: (appel: Appel) => Response): { api: ClientApi; appels: Appel[] } {
	const appels: Appel[] = [];
	const faux = (async (entree: string, init: RequestInit) => {
		if (entree === '/api/session') {
			return json({
				id: 'session-de-test',
				nature: 'complete',
				methode: 'passkey',
				cree_le: '2026-11-19T08:00:00.000000Z',
				fin_absolue: '2026-11-19T20:00:00.000000Z',
				fin_inactivite: '2026-11-19T08:30:00.000000Z',
				derniere_verification: '2026-11-19T08:00:00.000000Z',
				fraiche: true,
				fraiche_jusqu_a: '2026-11-19T08:05:00.000000Z',
				csrf: 'jeton-de-test'
			});
		}
		const appel = {
			methode: init.method ?? 'GET',
			chemin: entree,
			corps: typeof init.body === 'string' ? JSON.parse(init.body) : undefined
		};
		appels.push(appel);
		return reponse(appel);
	}) as typeof fetch;
	return { api: creerClient({ fetch: faux }), appels };
}
