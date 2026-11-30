import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import type {
	BalanceAgee,
	BalanceAuxiliaire,
	BlocTiers,
	EditionTiers,
	GrandLivreAuxiliaire
} from './api/editions-tiers.ts';
import {
	annuaireDe,
	curseurSuivant,
	editionTiersVide,
	fusionnerPage,
	grouperParCompte,
	libelleCompte,
	libelleTiers,
	libelleTranche,
	messageAvertissementTiers,
	messageLignesSansTiers
} from './editions-tiers.ts';
import type { Uuid } from './api/types.ts';
import { fixerLangue } from './i18n/index.ts';

const T1 = '7a1d0000-0000-4000-8000-000000000001' as Uuid;
const T2 = '7a1d0000-0000-4000-8000-000000000002' as Uuid;
const T3 = '7a1d0000-0000-4000-8000-000000000003' as Uuid;

const annuaire = annuaireDe(
	[
		{ id: T1, nom: 'Client Un', code: 'C001' },
		{ id: T2, nom: 'Client Deux' }
	],
	[{ numero: '411', intitule: 'Clients' }]
);

describe('noms', () => {
	it('code et nom du tiers, repli sur le début de l’identifiant, jamais l’identifiant entier', () => {
		assert.equal(libelleTiers(T1, annuaire), 'C001 — Client Un');
		assert.equal(libelleTiers(T2, annuaire), 'Client Deux');
		assert.equal(libelleTiers(T3, annuaire), 'Tiers 7a1d0000');
		assert.equal(libelleCompte('411', annuaire), '411 — Clients');
		assert.equal(libelleCompte('4111', annuaire), '4111');
	});
});

describe('tranches', () => {
	it('titres : non échu, tranches bornées, plus de la dernière borne reçue', () => {
		fixerLangue('fr');
		const bornes = [30, 60];
		assert.equal(libelleTranche({ nature: 'non_echu', de: null, a: null }, bornes), 'Non échu');
		assert.equal(libelleTranche({ nature: 'retard', de: 1, a: 30 }, bornes), '1 à 30 jours');
		assert.equal(libelleTranche({ nature: 'retard', de: 31, a: 60 }, bornes), '31 à 60 jours');
		assert.equal(libelleTranche({ nature: 'retard', de: 61, a: null }, bornes), 'Plus de 60 jours');
	});
});

describe('avertissements', () => {
	it('lettrage hors périmètre : nombre cité ; code inconnu : cité tel quel', () => {
		assert.match(
			messageAvertissementTiers({ code: 'lettrage_hors_perimetre', nombre: 3 }),
			/^3 lien\(s\) de lettrage/
		);
		assert.match(
			messageAvertissementTiers({ code: 'autre_code', nombre: 2 }),
			/« autre_code » \(2\)/
		);
		assert.equal(messageLignesSansTiers(0), null);
		assert.match(messageLignesSansTiers(4) ?? '', /^4 ligne\(s\) sans tiers/);
	});
});

describe('pages', () => {
	const ligneAgee = (tiers: string, compte = '411') => ({
		compte,
		tiers,
		colonnes: [],
		solde: '0',
		lignes: []
	});
	const entete = {
		exercice: null,
		du: '2026-01-01',
		au: '2026-03-31',
		mode: 'definitif' as const,
		brouillons_exclus: { desequilibres: 0, illisibles: 0 },
		lignes_collectives_sans_tiers: 0,
		avertissements: []
	};
	const agee = (tiers: string[], suivant: string | null, solde = '1'): EditionTiers => ({
		nature: 'balance-agee',
		edition: {
			...entete,
			bornes: [30],
			colonnes: [],
			totaux: { colonnes: [], soldes_debiteurs: solde, soldes_crediteurs: '0' },
			comptes: [],
			tiers: tiers.map((t) => ligneAgee(t)),
			suivant
		} as unknown as BalanceAgee
	});

	it('les tiers s’ajoutent, les totaux et le curseur sont ceux de la page la plus récente', () => {
		const un = agee([T1], `411_${T1}`, '10');
		const deux = fusionnerPage(un, agee([T2], null, '20'));
		assert.equal(deux.nature, 'balance-agee');
		if (deux.nature !== 'balance-agee') return;
		assert.deepEqual(
			deux.edition.tiers.map((t) => t.tiers),
			[T1, T2]
		);
		assert.equal(deux.edition.totaux.soldes_debiteurs, '20');
		assert.equal(curseurSuivant(deux), null);
		assert.equal(curseurSuivant(un), `411_${T1}`);
	});

	it('un curseur rejoué ne duplique rien ; même tiers sur deux comptes : deux blocs', () => {
		const un = agee([T1], 'x');
		const rejoue = fusionnerPage(un, agee([T1], null));
		assert.equal(rejoue.nature === 'balance-agee' && rejoue.edition.tiers.length, 1);
		const autreCompte: EditionTiers = {
			nature: 'balance-agee',
			edition: { ...(agee([], null).edition as BalanceAgee), tiers: [ligneAgee(T1, '4111')] }
		} as unknown as EditionTiers;
		const deux = fusionnerPage(un, autreCompte);
		assert.equal(deux.nature === 'balance-agee' && deux.edition.tiers.length, 2);
	});

	it('grand livre, relevé et balance : blocs ou lignes ajoutés sans doublon', () => {
		const bloc = (tiers: Uuid): BlocTiers => ({
			compte: '411',
			tiers,
			solde_ouverture: '0',
			lignes: [],
			total_debit: '0',
			total_credit: '0',
			solde_final: '0'
		});
		const gl = (blocs: BlocTiers[], suivant: string | null): EditionTiers => ({
			nature: 'grand-livre',
			edition: { ...entete, blocs, suivant } as GrandLivreAuxiliaire
		});
		const f = fusionnerPage(gl([bloc(T1)], 'x'), gl([bloc(T1), bloc(T2)], null));
		assert.equal(f.nature === 'grand-livre' && f.edition.blocs.length, 2);
		const bal = (valeurs: string[]): EditionTiers => ({
			nature: 'balance',
			edition: {
				...entete,
				format: 2,
				colonnes: [],
				totaux: [],
				totaux_comptes: [],
				suivant: null,
				lignes: valeurs.map((t) => ({ compte: '411', tiers: t, valeurs: [] }))
			} as unknown as BalanceAuxiliaire
		});
		const b = fusionnerPage(bal([T1]), bal([T2]));
		assert.equal(b.nature === 'balance' && b.edition.lignes.length, 2);
	});

	it('une page d’une autre nature remplace l’édition ; vide ou non', () => {
		const un = agee([T1], null);
		const autre = {
			nature: 'grand-livre',
			edition: { ...entete, blocs: [], suivant: null }
		} as EditionTiers;
		assert.equal(fusionnerPage(un, autre), autre);
		assert.equal(editionTiersVide(autre), true);
		assert.equal(editionTiersVide(un), false);
	});

	it('regroupement par compte dans l’ordre reçu', () => {
		const g = grouperParCompte([
			{ compte: '401', n: 1 },
			{ compte: '401', n: 2 },
			{ compte: '411', n: 3 }
		]);
		assert.deepEqual(
			g.map((x) => [x.compte, x.elements.length]),
			[
				['401', 2],
				['411', 1]
			]
		);
		assert.deepEqual(grouperParCompte([]), []);
	});
});
