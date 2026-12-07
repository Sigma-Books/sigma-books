import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import type { LigneReleve } from './api/releves.ts';
import { regionalDe } from './regional-exemples.ts';
import {
	fusionnerLignesReleve,
	lignesAProposer,
	lireColonne,
	lireRangs,
	profilDepuisSaisie,
	regleDepuisSaisie,
	SAISIE_PROFIL_VIDE,
	SAISIE_REGLE_VIDE,
	saisieDepuisProfil,
	type SaisieProfil
} from './releves.ts';
import { diagnostiquerMontantSigne } from './releves-montants.ts';
import { estCanoniqueSigne, lireCanoniqueSigne, versSaisie } from './montants.ts';

const R = regionalDe({ decimales: 2 });
const profil = (surcharges: Partial<SaisieProfil> = {}): SaisieProfil => ({
	...structuredClone(SAISIE_PROFIL_VIDE),
	nom: 'Banque exemple',
	delimiteur: ';',
	formatDate: '%d/%m/%Y',
	separateurDecimal: ',',
	...surcharges,
	colonnes: {
		...SAISIE_PROFIL_VIDE.colonnes,
		date: 'Date',
		libelle: '2',
		montant: 'Montant',
		...surcharges.colonnes
	}
});

describe('montants signés', () => {
	it('lisent le signe, refusent le flottant exponentiel et « -0 »', () => {
		assert.equal(lireCanoniqueSigne('-1500.50'), '-1500.5');
		assert.equal(lireCanoniqueSigne('-0'), '0');
		assert.equal(lireCanoniqueSigne('1e3'), null);
		assert.equal(lireCanoniqueSigne('+5'), null);
		assert.ok(estCanoniqueSigne('-12.5'));
		assert.ok(!estCanoniqueSigne('-12.50'));
	});

	it('un montant prérempli repasse par le format du dossier puis se relit à l’identique', () => {
		const fr2 = regionalDe({ decimales: 2, langue: 'fr' });
		const saisie = versSaisie('-1500.5', fr2);
		assert.equal(saisie, '-1500,5');
		assert.deepEqual(diagnostiquerMontantSigne(saisie, fr2), { ok: true, montant: '-1500.5' });
	});

	it('la saisie signée suit le format du dossier', () => {
		const l = diagnostiquerMontantSigne('-1 500,5', R);
		assert.deepEqual(l, { ok: true, montant: '-1500.5' });
		assert.equal(diagnostiquerMontantSigne('abc', R).ok, false);
	});
});

describe('profil d’import', () => {
	it('colonne : un entier est un rang, un texte un titre, le vide rien', () => {
		assert.equal(lireColonne('3'), 3);
		assert.equal(lireColonne(' Libellé '), 'Libellé');
		assert.equal(lireColonne(' '), undefined);
	});

	it('construit le profil sans inventer de défaut', () => {
		const r = profilDepuisSaisie(profil());
		assert.ok(r.ok);
		if (!r.ok) return;
		assert.equal(r.profil.format_date, '%d/%m/%Y');
		assert.deepEqual(r.profil.colonnes, { date: 'Date', libelle: 2, montant: 'Montant' });
		assert.equal(r.profil.separateur_milliers, undefined);
	});

	it('signale ce qui manque : délimiteur, date, colonnes de montant', () => {
		const r = profilDepuisSaisie(
			profil({ delimiteur: '', formatDate: '', colonnes: { montant: '' } as never })
		);
		assert.ok(!r.ok);
		if (r.ok) return;
		assert.ok(r.problemes.includes('delimiteur'));
		assert.ok(r.problemes.includes('format_date'));
		assert.ok(r.problemes.includes('colonne_montant'));
	});

	it('débit et crédit excluent le montant signé', () => {
		const r = profilDepuisSaisie(
			profil({
				modeMontant: 'debit_credit',
				colonnes: {
					...SAISIE_PROFIL_VIDE.colonnes,
					date: '0',
					montant: '5',
					debit: '3',
					credit: '4'
				}
			})
		);
		assert.ok(r.ok);
		if (!r.ok) return;
		assert.equal(r.profil.colonnes.montant, undefined);
		assert.equal(r.profil.colonnes.debit, 3);
		assert.equal(r.profil.colonnes.credit, 4);
	});

	it('une nouvelle version repart du profil existant', () => {
		const r = profilDepuisSaisie(profil({ separateurMilliers: ' ', signeInverse: true }));
		assert.ok(r.ok);
		if (!r.ok) return;
		const s = saisieDepuisProfil(r.nom, r.profil);
		assert.equal(s.separateurMilliers, ' ');
		assert.equal(s.signeInverse, true);
		assert.equal(s.colonnes.libelle, '2');
		assert.equal(s.modeMontant, 'signe');
	});
});

describe('règle de suggestion', () => {
	it('exige un nom, un rang et un compte ; lit les bornes signées', () => {
		const vide = regleDepuisSaisie(SAISIE_REGLE_VIDE, R);
		assert.ok(!vide.ok);
		const r = regleDepuisSaisie(
			{
				...SAISIE_REGLE_VIDE,
				nom: 'Frais',
				compte: '627',
				sens: 'sortie',
				montantMax: '-1,5',
				modeLibelle: 'contient',
				valeurLibelle: 'FRAIS'
			},
			R
		);
		assert.ok(r.ok);
		if (!r.ok) return;
		assert.equal(r.regle.montant_max, '-1.5');
		assert.deepEqual(r.regle.libelle, { mode: 'contient', valeur: 'FRAIS' });
		assert.equal(r.regle.effet.compte, '627');
	});

	it('refuse un critère de libellé sans texte', () => {
		const r = regleDepuisSaisie(
			{ ...SAISIE_REGLE_VIDE, nom: 'x', compte: '627', modeLibelle: 'expression' },
			R
		);
		assert.ok(!r.ok);
	});
});

describe('lignes', () => {
	const ligne = (n: number, statut: LigneReleve['statut'] = 'a_proposer'): LigneReleve =>
		({
			id: `00000000-0000-4000-8000-${String(n).padStart(12, '0')}`,
			ligne: n,
			statut
		}) as LigneReleve;

	it('rangs saisis : entiers positifs distincts, sinon null', () => {
		assert.deepEqual(lireRangs('3, 5 3;7'), [3, 5, 7]);
		assert.deepEqual(lireRangs(''), []);
		assert.equal(lireRangs('0'), null);
		assert.equal(lireRangs('a'), null);
		assert.equal(lireRangs('1 2 3', 2), null);
	});

	it('fusionne les pages sans doublon, dans l’ordre du fichier', () => {
		const lues = [ligne(1), ligne(2)];
		const fusion = fusionnerLignesReleve(lues, [ligne(2), ligne(3)]);
		assert.deepEqual(
			fusion.map((l) => l.ligne),
			[1, 2, 3]
		);
		assert.equal(lignesAProposer([ligne(1), ligne(2, 'proposee')]).length, 1);
	});
});
