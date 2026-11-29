import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import { ErreurApi } from './api/erreurs.ts';
import type { EnteteTiers, PageTiers } from './api/tiers.ts';
import type { Uuid } from './api/types.ts';
import { ChargeurTiers } from './chargeur-tiers.ts';

const U = (n: number) => `00000000-0000-4000-8000-${String(n).padStart(12, '0')}` as Uuid;
const tiers = (n: number): EnteteTiers => ({
	id: U(n),
	code: `T${n}`,
	nom: `Tiers ${n}`,
	type: 'client',
	compte_collectif: '4111',
	actif: true,
	devise: null,
	assujetti_tva: false,
	soumis_retenue: false,
	condition_reglement: null
});

function cree(pages: Record<string, PageTiers | ErreurApi>, premiere?: PageTiers) {
	const demandes: (string | null)[] = [];
	let changements = 0;
	const c: ChargeurTiers = new ChargeurTiers(
		{
			lirePage: async (apres) => {
				demandes.push(apres);
				const r = pages[apres ?? 'debut'];
				if (r === undefined) throw new Error('page inattendue');
				if (r instanceof ErreurApi) throw r;
				return r;
			}
		},
		() => (changements += 1),
		premiere
	);
	return { c, demandes, changements: () => changements };
}

describe('chargeur de tiers', () => {
	it('part de la première page fournie et lit la suivante par son curseur', async () => {
		const { c, demandes } = cree(
			{ [U(2)]: { tiers: [tiers(3)], suite: null } },
			{ tiers: [tiers(1), tiers(2)], suite: U(2) }
		);
		assert.equal(c.aSuite, true);
		await c.charger();
		assert.deepEqual(demandes, [U(2)]);
		assert.deepEqual(
			c.vue.tiers.map((t) => t.id),
			[U(1), U(2), U(3)]
		);
		assert.equal(c.aSuite, false);
		// Fin de liste : plus aucune lecture.
		await c.charger();
		assert.equal(demandes.length, 1);
	});

	it('sans page fournie, lit la première', async () => {
		const { c, demandes } = cree({ debut: { tiers: [tiers(1)], suite: null } });
		await c.charger();
		assert.deepEqual(demandes, [null]);
		assert.equal(c.vue.tiers.length, 1);
	});

	it('une demande pendant une lecture est ignorée', async () => {
		const { c, demandes } = cree(
			{ [U(1)]: { tiers: [tiers(2)], suite: null } },
			{ tiers: [tiers(1)], suite: U(1) }
		);
		await Promise.all([c.charger(), c.charger(), c.charger()]);
		assert.equal(demandes.length, 1);
		assert.equal(c.vue.enCours, false);
	});

	it('un tiers déjà reçu n’est pas doublé', async () => {
		const { c } = cree(
			{ [U(1)]: { tiers: [tiers(1), tiers(2)], suite: null } },
			{ tiers: [tiers(1)], suite: U(1) }
		);
		await c.charger();
		assert.deepEqual(
			c.vue.tiers.map((t) => t.id),
			[U(1), U(2)]
		);
	});

	it('une erreur garde la liste chargée et permet de réessayer', async () => {
		const pages: Record<string, PageTiers | ErreurApi> = {
			[U(1)]: new ErreurApi('reseau', null)
		};
		const { c, demandes } = cree(pages, { tiers: [tiers(1)], suite: U(1) });
		await c.charger();
		assert.equal(c.vue.erreur?.code, 'reseau');
		assert.equal(c.vue.tiers.length, 1);
		assert.equal(c.vue.enCours, false);
		assert.equal(c.aSuite, true);
		pages[U(1)] = { tiers: [tiers(2)], suite: null };
		await c.charger();
		assert.equal(c.vue.erreur, null);
		assert.equal(c.vue.tiers.length, 2);
		assert.equal(demandes.length, 2);
	});

	it('une erreur qui n’est pas de l’API remonte', async () => {
		const { c } = cree({}, { tiers: [tiers(1)], suite: U(1) });
		await assert.rejects(c.charger(), /page inattendue/);
	});

	it('un chargeur détruit n’écrit plus rien', async () => {
		const { c, changements } = cree(
			{ [U(1)]: { tiers: [tiers(2)], suite: null } },
			{ tiers: [tiers(1)], suite: U(1) }
		);
		const lecture = c.charger();
		c.detruire();
		await lecture;
		assert.equal(c.vue.tiers.length, 1);
		assert.equal(changements(), 1);
		await c.charger();
		assert.equal(changements(), 1);
	});

	it('un changement de filtre repart de zéro et ne garde rien de l’ancienne liste', async () => {
		const { c, demandes } = cree(
			{ debut: { tiers: [tiers(7)], suite: null } },
			{ tiers: [tiers(1), tiers(2)], suite: U(2) }
		);
		c.recommencer();
		assert.equal(c.vue.tiers.length, 0);
		assert.equal(c.vue.suite, null);
		assert.equal(c.vue.erreur, null);
		await c.charger();
		// La première page du nouveau filtre, pas la suite de l'ancien curseur.
		assert.deepEqual(demandes, [null]);
		assert.deepEqual(
			c.vue.tiers.map((t) => t.id),
			[U(7)]
		);
	});

	it('la réponse tardive d’un ancien filtre est jetée', async () => {
		const lectures: ((p: PageTiers) => void)[] = [];
		const c = new ChargeurTiers(
			{
				lirePage: () => new Promise<PageTiers>((resolve) => lectures.push(resolve))
			},
			() => {},
			{ tiers: [tiers(1)], suite: U(1) }
		);
		const ancienne = c.charger();
		// L'utilisateur change le filtre avant la réponse : la lecture en cours est abandonnée.
		c.recommencer();
		assert.equal(c.vue.enCours, false);
		const nouvelle = c.charger();
		assert.equal(lectures.length, 2);
		lectures[1]!({ tiers: [tiers(9)], suite: null });
		await nouvelle;
		// La réponse de l'ancien filtre arrive après : elle ne se mêle pas à la nouvelle liste.
		lectures[0]!({ tiers: [tiers(2), tiers(3)], suite: U(3) });
		await ancienne;
		assert.deepEqual(
			c.vue.tiers.map((t) => t.id),
			[U(9)]
		);
		assert.equal(c.vue.suite, null);
		assert.equal(c.vue.enCours, false);
	});

	it('l’erreur tardive d’un ancien filtre n’écrase pas la nouvelle liste', async () => {
		const rejets: ((e: unknown) => void)[] = [];
		const c = new ChargeurTiers(
			{
				lirePage: (apres) =>
					apres === null
						? Promise.resolve({ tiers: [tiers(9)], suite: null })
						: new Promise<PageTiers>((_, rejet) => rejets.push(rejet))
			},
			() => {},
			{ tiers: [tiers(1)], suite: U(1) }
		);
		const ancienne = c.charger();
		c.recommencer();
		await c.charger();
		rejets[0]!(new ErreurApi('reseau', null));
		await ancienne;
		assert.equal(c.vue.erreur, null);
		assert.deepEqual(
			c.vue.tiers.map((t) => t.id),
			[U(9)]
		);
	});
});
