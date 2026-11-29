import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import { ActionSensible } from './action-tiers.ts';
import { ErreurApi } from './api/erreurs.ts';
import type { IssueSensible } from './fraicheur.ts';

interface Options {
	issue?: IssueSensible<string> | 'refus';
	echec?: Error;
	actualiserEchoue?: boolean;
}

function cree({ issue = { fait: true, valeur: 'ok' }, echec, actualiserEchoue }: Options = {}) {
	const journal: string[] = [];
	const livrer: { liberer: () => void } = { liberer: () => {} };
	let bloque = false;
	const a: ActionSensible<string> = new ActionSensible<string>(
		{
			executer: async () => {
				journal.push('requete');
				if (bloque) await new Promise<void>((r) => (livrer.liberer = r));
				if (echec) throw echec;
				return 'ok';
			},
			executerSensible: async <U>(travail: () => Promise<U>) => {
				journal.push('sensible');
				if (issue === 'refus' || (typeof issue === 'object' && !issue.fait)) {
					return { fait: false } as IssueSensible<U>;
				}
				return { fait: true, valeur: await travail() } as IssueSensible<U>;
			},
			actualiser: async () => {
				journal.push('actualiser');
				if (actualiserEchoue) throw new Error('relecture');
			}
		},
		() => {}
	);
	return { a, journal, bloquer: () => (bloque = true), livrer };
}

describe('action sensible sur un tiers', () => {
	it('rien n’est envoyé avant le second temps', async () => {
		const { a, journal } = cree();
		assert.equal(a.vue.phase, 'saisie');
		// Confirmer sans avoir préparé : ignoré.
		await a.confirmer();
		assert.deepEqual(journal, []);
		a.preparer();
		assert.equal(a.vue.phase, 'confirmation');
		assert.deepEqual(journal, []);
		a.retour();
		assert.equal(a.vue.phase, 'saisie');
		await a.confirmer();
		assert.deepEqual(journal, []);
	});

	it('confirmation : requête sous ré-authentification, puis relecture', async () => {
		const { a, journal } = cree();
		a.preparer();
		await a.confirmer();
		assert.deepEqual(journal, ['sensible', 'requete', 'actualiser']);
		assert.equal(a.vue.phase, 'fait');
		assert.equal(a.vue.resultat, 'ok');
		assert.equal(a.vue.enCours, false);
		// Une fois faite, la préparation est ignorée.
		a.preparer();
		assert.equal(a.vue.phase, 'fait');
		a.recommencer();
		assert.equal(a.vue.phase, 'saisie');
		assert.equal(a.vue.resultat, null);
	});

	it('une ré-authentification non faite n’envoie rien et reste en confirmation', async () => {
		const { a, journal } = cree({ issue: 'refus' });
		a.preparer();
		await a.confirmer();
		assert.deepEqual(journal, ['sensible']);
		assert.equal(a.vue.reauthAnnulee, true);
		assert.equal(a.vue.phase, 'confirmation');
		assert.equal(a.vue.enCours, false);
	});

	it('un refus du serveur est affiché et ramène à la saisie', async () => {
		const refus = new ErreurApi('conflit', 409, null, null, {
			motif: 'tiers_brouillon_en_cours',
			nombre: null,
			ligne: null,
			refus: []
		});
		const { a, journal } = cree({ echec: refus });
		a.preparer();
		await a.confirmer();
		assert.equal(a.vue.erreur, refus);
		assert.equal(a.vue.phase, 'saisie');
		assert.deepEqual(journal, ['sensible', 'requete']);
		// Une nouvelle tentative efface l'erreur.
		a.preparer();
		assert.equal(a.vue.erreur, null);
	});

	it('une réponse 2xx illisible : peut-être faite, relue, jamais rejouée', async () => {
		const { a, journal } = cree({ echec: new ErreurApi('reponse_invalide', 200) });
		a.preparer();
		await a.confirmer();
		assert.equal(a.vue.incertaine, true);
		assert.equal(a.vue.phase, 'fait');
		assert.deepEqual(journal, ['sensible', 'requete', 'actualiser']);
		await a.confirmer();
		assert.equal(journal.filter((j) => j === 'requete').length, 1);
	});

	it('une relecture qui échoue ne défait pas l’action', async () => {
		const { a } = cree({ actualiserEchoue: true });
		a.preparer();
		await a.confirmer();
		assert.equal(a.vue.phase, 'fait');
		assert.equal(a.vue.erreur, null);
	});

	it('une seconde confirmation pendant la première est ignorée', async () => {
		const { a, journal, bloquer, livrer } = cree();
		bloquer();
		a.preparer();
		const premiere = a.confirmer();
		const seconde = a.confirmer();
		assert.equal(a.vue.enCours, true);
		// Pendant la requête, ni retour ni nouvelle préparation.
		a.retour();
		assert.equal(a.vue.phase, 'confirmation');
		await Promise.resolve();
		livrer.liberer();
		await Promise.all([premiere, seconde]);
		assert.equal(journal.filter((j) => j === 'requete').length, 1);
	});

	it('une erreur qui n’est pas de l’API remonte', async () => {
		const { a } = cree({ echec: new TypeError('cible') });
		a.preparer();
		await assert.rejects(a.confirmer(), TypeError);
		assert.equal(a.vue.enCours, false);
	});

	it('un contrôleur détruit n’écrit plus rien', async () => {
		const { a, bloquer, livrer } = cree();
		bloquer();
		a.preparer();
		const lancee = a.confirmer();
		a.detruire();
		await Promise.resolve();
		livrer.liberer();
		await lancee;
		assert.notEqual(a.vue.phase, 'fait');
	});
});
