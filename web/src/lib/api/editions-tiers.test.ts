import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import type { ClientApi } from './client.ts';
import {
	estBalanceAgee,
	estBalanceAuxiliaire,
	estGrandLivreAuxiliaire,
	estReleve,
	figerFiltre,
	filtreTiersVide,
	lireBalanceAgee,
	lireBornes,
	lireEditionTiers,
	lireReleve,
	messageFiltreTiers,
	requeteLienReleveTiers,
	parametresEditionTiers,
	verifierFiltreTiers,
	type BalanceAgee,
	type EditionTiers
} from './editions-tiers.ts';
import { ErreurApi, lireDetailRefus } from './erreurs.ts';
import { estBornesInvalides, messageEditionTiers } from './messages-editions.ts';
import { lireUuid, type Uuid } from './types.ts';

const C = lireUuid('0b0f6c43-7c47-4a43-9d1e-2f4f6f0a1b2c') as Uuid;
const D = lireUuid('1b0f6c43-7c47-4a43-9d1e-2f4f6f0a1b2c') as Uuid;
const T1 = '7a1d0000-0000-4000-8000-000000000001';
const T2 = '7a1d0000-0000-4000-8000-000000000002';

const entete = {
	exercice: null,
	du: '2026-01-01',
	au: '2026-03-31',
	mode: 'definitif',
	brouillons_exclus: { desequilibres: 0, illisibles: 0 },
	lignes_collectives_sans_tiers: 0,
	avertissements: []
};
const col = { debit: '0', credit: '0' };
const total = {
	colonnes: [col, col, col],
	soldes_debiteurs: '1000',
	soldes_crediteurs: '0'
};
const agee = {
	...entete,
	bornes: [30],
	colonnes: [
		{ nature: 'non_echu', de: null, a: null },
		{ nature: 'retard', de: 1, a: 30 },
		{ nature: 'retard', de: 31, a: null }
	],
	totaux: total,
	comptes: [{ compte: '411', totaux: total }],
	tiers: [
		{
			compte: '411',
			tiers: T1,
			colonnes: [{ debit: '1000', credit: '0' }, col, col],
			solde: '1000',
			lignes: [
				{
					ecriture: null,
					numero: null,
					position: 1,
					provisoire: true,
					date: '2026-03-01',
					echeance: '2026-04-01',
					retard_jours: -1,
					tranche: 0,
					sens: 'debit',
					montant: '1000',
					residuel: '1000'
				}
			]
		}
	],
	suivant: null
};
const ligneAux = {
	ecriture: T2,
	numero: 'VT-2026-000001',
	position: 1,
	provisoire: false,
	date: '2026-03-01',
	journal: 'VT',
	date_valeur_comptable: null,
	libelle: 'Facture',
	debit: '1000',
	credit: '0',
	solde: '1000',
	echeance: '2026-04-01',
	residuel: '1000',
	statut: 'ouverte',
	lettres: [{ lettre: 'A', posterieure: true }]
};
const bloc = {
	compte: '411',
	tiers: T1,
	solde_ouverture: '0',
	lignes: [ligneAux],
	total_debit: '1000',
	total_credit: '0',
	solde_final: '1000'
};

describe('gardes des éditions de tiers', () => {
	it('balance âgée : colonnes, bornes et montants cohérents', () => {
		assert.equal(estBalanceAgee(agee), true);
		assert.equal(estBalanceAgee({ ...agee, bornes: [30, 60] }), false);
		assert.equal(estBalanceAgee({ ...agee, totaux: { ...total, soldes_debiteurs: 1000 } }), false);
		assert.equal(estBalanceAgee({ ...agee, totaux: { ...total, colonnes: [col] } }), false);
		assert.equal(estBalanceAgee({ ...agee, suivant: 'a b' }), false);
		assert.equal(estBalanceAgee({ ...agee, suivant: `411_${T1}` }), true);
		assert.equal(estBalanceAgee({ ...agee, mode: 'autre' }), false);
		const t = agee.tiers[0]!;
		const hors = { ...t, lignes: [{ ...t.lignes[0]!, tranche: 3 }] };
		assert.equal(estBalanceAgee({ ...agee, tiers: [hors] }), false);
		assert.equal(estBalanceAgee({ ...agee, tiers: [{ ...t, tiers: 'pas-un-uuid' }] }), false);
		assert.equal(estBalanceAgee({ ...agee, avertissements: [{ code: 'X Y', nombre: 1 }] }), false);
	});

	it('grand livre et relevé : blocs, lettres et statuts', () => {
		const gl = { ...entete, blocs: [bloc], suivant: null };
		assert.equal(estGrandLivreAuxiliaire(gl), true);
		assert.equal(
			estGrandLivreAuxiliaire({ ...gl, blocs: [{ ...bloc, solde_final: 1000 }] }),
			false
		);
		const l = { ...ligneAux, statut: 'inconnu' };
		assert.equal(estGrandLivreAuxiliaire({ ...gl, blocs: [{ ...bloc, lignes: [l] }] }), false);
		assert.equal(estReleve({ ...gl, id: T1, contenu: 'ouvertes' }), true);
		assert.equal(estReleve({ ...gl, id: T1, contenu: 'autre' }), false);
		assert.equal(estReleve({ ...gl, contenu: 'activite' }), false);
	});

	it('balance auxiliaire : autant de colonnes que le format', () => {
		const b = {
			...entete,
			format: 2,
			colonnes: ['solde_debiteur', 'solde_crediteur'],
			lignes: [{ compte: '411', tiers: T1, valeurs: ['5', '0'] }],
			totaux: ['5', '0'],
			totaux_comptes: [{ compte: '411', totaux: ['5', '0'] }],
			suivant: null
		};
		assert.equal(estBalanceAuxiliaire(b), true);
		assert.equal(estBalanceAuxiliaire({ ...b, format: 4 }), false);
		assert.equal(estBalanceAuxiliaire({ ...b, totaux: ['5'] }), false);
		assert.equal(
			estBalanceAuxiliaire({ ...b, lignes: [{ compte: '411', tiers: T1, valeurs: [5, 0] }] }),
			false
		);
	});
});

describe('bornes saisies : la forme seule est contrôlée', () => {
	it('lit des entiers séparés par virgules ou espaces, sans rien décider de l’ordre', () => {
		assert.deepEqual(lireBornes('30, 60 90'), [30, 60, 90]);
		assert.deepEqual(lireBornes(''), []);
		// Ni l'ordre, ni la nullité, ni le nombre ne sont jugés ici : c'est l'affaire du serveur.
		assert.deepEqual(lireBornes('60,30,0,30'), [60, 30, 0, 30]);
		assert.equal(lireBornes('30,x'), null);
		assert.equal(lireBornes('-5'), null);
		assert.equal(lireBornes('1.5'), null);
		assert.equal(lireBornes('99999999999'), null);
	});

	it('un nombre excessif de bornes est refusé avant l’appel (taille de liste du serveur)', () => {
		const f = {
			...filtreTiersVide(),
			bornes: Array.from({ length: 51 }, (_, i) => i + 1).join(',')
		};
		assert.deepEqual(verifierFiltreTiers(f, 'balance-agee'), ['trop_de_bornes']);
		const ok = { ...filtreTiersVide(), bornes: '60,30,30' };
		assert.deepEqual(verifierFiltreTiers(ok, 'balance-agee'), []);
	});
});

describe('contrôles de confort', () => {
	it('filtre vide : rien à signaler, sauf le tiers du relevé', () => {
		for (const n of ['balance-agee', 'grand-livre', 'balance'] as const) {
			assert.deepEqual(verifierFiltreTiers(filtreTiersVide(), n), [], n);
		}
		assert.deepEqual(verifierFiltreTiers(filtreTiersVide(), 'releve'), ['tiers_releve']);
		assert.deepEqual(verifierFiltreTiers({ ...filtreTiersVide(), tiersReleve: T1 }, 'releve'), []);
	});

	it('date, période, comptes et tiers', () => {
		const f = filtreTiersVide();
		assert.deepEqual(verifierFiltreTiers({ ...f, date: '2026-02-30' }, 'balance-agee'), ['date']);
		// Une date n'est contrôlée que là où elle sert ; la période, que là où elle sert.
		assert.deepEqual(verifierFiltreTiers({ ...f, date: '2026-02-30' }, 'grand-livre'), []);
		assert.deepEqual(verifierFiltreTiers({ ...f, du: '2026-02-30' }, 'grand-livre'), ['du']);
		assert.deepEqual(verifierFiltreTiers({ ...f, du: '2026-02-30' }, 'balance-agee'), []);
		assert.deepEqual(verifierFiltreTiers({ ...f, comptes: '0411' }, 'balance-agee'), ['comptes']);
		assert.deepEqual(verifierFiltreTiers({ ...f, tiers: ['x'] }, 'balance'), ['tiers']);
		const beaucoup = Array.from({ length: 51 }, () => T1);
		assert.deepEqual(verifierFiltreTiers({ ...f, tiers: beaucoup }, 'balance'), ['trop_de_tiers']);
		const releve = { ...f, tiersReleve: T1, contenu: 'ouvertes' as const, date: 'hier' };
		assert.deepEqual(verifierFiltreTiers(releve, 'releve'), ['date']);
	});

	it('chaque problème a un message du catalogue', () => {
		for (const p of [
			'date',
			'bornes',
			'trop_de_bornes',
			'tiers',
			'trop_de_tiers',
			'tiers_releve',
			'du',
			'comptes'
		] as const) {
			assert.ok(!/^filtre(_tiers)?\./.test(messageFiltreTiers(p)), p);
		}
	});
});

describe('paramètres de la requête', () => {
	it('balance âgée : date, mode, bornes, comptes, tiers, curseur ; rien d’autre', () => {
		const f = {
			...filtreTiersVide(),
			date: '2026-03-31',
			mode: 'provisoire' as const,
			bornes: '15, 45',
			comptes: '411 4111',
			tiers: [T1, T2],
			// Ces champs n'existent pas pour cette édition : ils ne partent pas.
			exercice: '2026',
			du: '2026-01-01',
			journaux: 'VT',
			format: 4 as const
		};
		const q = new URLSearchParams(parametresEditionTiers(f, 'balance-agee', `411_${T1}`));
		assert.deepEqual([...q.keys()].sort(), ['apres', 'bornes', 'comptes', 'date', 'mode', 'tiers']);
		assert.equal(q.get('bornes'), '15,45');
		assert.equal(q.get('comptes'), '411,4111');
		assert.equal(q.get('tiers'), `${T1},${T2}`);
		assert.equal(q.get('apres'), `411_${T1}`);
	});

	it('une saisie non vide part telle quelle, même sans aucun nombre : le serveur tranche', () => {
		for (const saisie of [',', ';', ' , ']) {
			const q = new URLSearchParams(
				parametresEditionTiers({ ...filtreTiersVide(), bornes: saisie }, 'balance-agee')
			);
			assert.equal(q.get('bornes'), saisie.trim(), JSON.stringify(saisie));
		}
		// Seule une saisie vide (ou blanche) laisse les bornes du serveur.
		const blanche = { ...filtreTiersVide(), bornes: '  ' };
		assert.equal(parametresEditionTiers(blanche, 'balance-agee'), '');
		// Les bornes en nombres sont normalisées en liste séparée par des virgules.
		const q = new URLSearchParams(
			parametresEditionTiers({ ...filtreTiersVide(), bornes: '60 30' }, 'balance-agee')
		);
		assert.equal(q.get('bornes'), '60,30');
	});

	it('champs vides : aucune borne envoyée (le serveur applique les siennes), ni date', () => {
		assert.equal(parametresEditionTiers(filtreTiersVide(), 'balance-agee'), '');
	});

	it('grand livre, balance : période, journaux, tiers, format', () => {
		const f = {
			...filtreTiersVide(),
			exercice: '2026',
			du: '2026-01-01',
			au: '2026-03-31',
			journaux: 'VT, AC',
			tiers: [T1],
			format: 8 as const,
			date: '2026-03-31',
			bornes: '30'
		};
		const gl = new URLSearchParams(parametresEditionTiers(f, 'grand-livre'));
		assert.deepEqual([...gl.keys()].sort(), ['au', 'du', 'exercice', 'journaux', 'tiers']);
		const bal = new URLSearchParams(parametresEditionTiers(f, 'balance'));
		assert.equal(bal.get('format'), '8');
		assert.equal(
			new URLSearchParams(parametresEditionTiers({ ...f, format: 6 }, 'balance')).has('format'),
			false
		);
	});

	it('relevé : contenu, puis date (lignes ouvertes) ou période (activité), jamais de filtre de tiers', () => {
		const f = {
			...filtreTiersVide(),
			tiersReleve: T1,
			tiers: [T2],
			date: '2026-03-31',
			du: '2026-01-01',
			journaux: 'VT'
		};
		const activite = new URLSearchParams(parametresEditionTiers(f, 'releve'));
		assert.deepEqual([...activite.keys()].sort(), ['contenu', 'du', 'journaux']);
		const ouvertes = new URLSearchParams(
			parametresEditionTiers({ ...f, contenu: 'ouvertes' }, 'releve')
		);
		assert.deepEqual([...ouvertes.keys()].sort(), ['contenu', 'date']);
		assert.equal(ouvertes.get('contenu'), 'ouvertes');
	});

	it('valeurs hostiles encodées, curseur douteux refusé', () => {
		const q = parametresEditionTiers(
			{ ...filtreTiersVide(), comptes: '4&mode=x#' },
			'balance-agee'
		);
		assert.ok(!q.includes('&mode='));
		assert.throws(
			() => parametresEditionTiers(filtreTiersVide(), 'balance-agee', 'a&b'),
			TypeError
		);
	});
});

describe('filtre figé pour les pages suivantes', () => {
	it('écrit les valeurs que le serveur a retenues (date, bornes, exercice, période)', () => {
		const f = { ...filtreTiersVide(), comptes: '411' };
		const e1: EditionTiers = { nature: 'balance-agee', edition: agee as unknown as BalanceAgee };
		const fige = figerFiltre(f, e1);
		assert.equal(fige.date, '2026-03-31');
		assert.equal(fige.bornes, '30');
		assert.equal(fige.comptes, '411');
		assert.equal(f.date, '', 'le filtre saisi n’est pas modifié');
		const gl = {
			nature: 'grand-livre',
			edition: { ...entete, exercice: '2026', blocs: [], suivant: null }
		} as unknown as EditionTiers;
		const f2 = figerFiltre(filtreTiersVide(), gl);
		assert.deepEqual([f2.exercice, f2.du, f2.au], ['2026', '2026-01-01', '2026-03-31']);
		const rel = {
			nature: 'releve',
			edition: { ...entete, id: T1, contenu: 'ouvertes', blocs: [], suivant: null }
		} as unknown as EditionTiers;
		assert.equal(figerFiltre(filtreTiersVide(), rel).date, '2026-03-31');
	});
});

describe('appels', () => {
	const faux = (reponse: unknown) => {
		const vus: string[] = [];
		const api = {
			lire: async (chemin: string, garde: (v: unknown) => boolean) => {
				vus.push(chemin);
				assert.equal(garde(reponse), true);
				return reponse;
			}
		} as unknown as ClientApi;
		return { api, vus };
	};
	const base = `/api/cabinets/${C}/dossiers/${D}/editions-tiers`;

	it('balance âgée sur le chemin du dossier, curseur transmis', async () => {
		const { api, vus } = faux(agee);
		await lireBalanceAgee(api, C, D, { ...filtreTiersVide(), date: '2026-03-31' });
		await lireBalanceAgee(api, C, D, filtreTiersVide(), `411_${T1}`);
		assert.deepEqual(vus, [
			`${base}/balance-agee?date=2026-03-31`,
			`${base}/balance-agee?apres=411_${T1}`
		]);
	});

	it('relevé : le tiers est un identifiant du chemin, vérifié', async () => {
		const { api, vus } = faux({ ...entete, id: T1, contenu: 'activite', blocs: [], suivant: null });
		await lireReleve(api, C, D, { ...filtreTiersVide(), tiersReleve: T1 });
		assert.deepEqual(vus, [`${base}/releves/${T1}?contenu=activite`]);
		await assert.rejects(
			async () => lireReleve(api, C, D, { ...filtreTiersVide(), tiersReleve: '../x' }),
			TypeError
		);
	});

	it('lecture générique : la nature accompagne l’édition', async () => {
		const { api } = faux(agee);
		const e = await lireEditionTiers(api, C, D, 'balance-agee', filtreTiersVide());
		assert.equal(e.nature, 'balance-agee');
	});
});

describe('refus du serveur', () => {
	const refus = (motif: string, statut = 422) =>
		new ErreurApi('refus', statut, null, null, lireDetailRefus({ erreur: motif }));

	it('422 bornes_invalides : message propre, sans citer de règle', () => {
		const e = refus('bornes_invalides');
		assert.equal(estBornesInvalides(e), true);
		const m = messageEditionTiers(e);
		assert.match(m, /bornes/);
		assert.doesNotMatch(m, /croissant|positi|quatre/);
	});

	it('un autre refus ou une autre erreur retombe sur les messages des éditions', () => {
		assert.equal(estBornesInvalides(refus('autre')), false);
		assert.equal(estBornesInvalides(refus('bornes_invalides', 409)), false);
		const trop = new ErreurApi(
			'conflit',
			409,
			null,
			null,
			lireDetailRefus({ erreur: 'edition_trop_volumineuse', nombre: 5 })
		);
		assert.match(messageEditionTiers(trop), /restreignez la période/);
	});
});

describe('requeteLienReleveTiers', () => {
	it("forme l'adresse du relevé d'un tiers avec ses seuls identifiants", () => {
		assert.equal(
			requeteLienReleveTiers(C, D, T1),
			`cabinet=${C}&dossier=${D}&edition=releve&tiers=${T1}`
		);
	});

	it("refuse un identifiant qui n'est pas un UUID (aucune injection dans l'adresse)", () => {
		assert.equal(requeteLienReleveTiers(C, D, 'x&edition=balance'), null);
		assert.equal(requeteLienReleveTiers('../', D, T1), null);
		assert.equal(requeteLienReleveTiers(C, '', T1), null);
	});
});
