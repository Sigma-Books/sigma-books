// Rendu des écrans de la file de validation avec des textes hostiles (compilation Svelte pour le
// serveur, sans navigateur) : tout texte du modèle ou d'un document est rendu **comme du texte**,
// jamais comme du balisage, et porte l'isolation bidirectionnelle.

import assert from 'node:assert/strict';
import { register } from 'node:module';
import { test } from 'node:test';
import type { Brouillon } from '#lib/api/brouillard.ts';
import type { Doublon, Proposition } from '#lib/api/file-validation.ts';
import { lireUuid, type Uuid } from '#lib/api/types.ts';

register('../../../test-support/svelte-hooks.ts', import.meta.url);
const { render } = await import('svelte/server');
const { default: Detail } = await import('./DetailProposition.svelte');
const { default: File } = await import('./FileValidation.svelte');
const { default: PieceRejetee } = await import('./PieceRejetee.svelte');
const { default: BarreLot } = await import('./BarreLot.svelte');
const { default: ResultatLot } = await import('./ResultatLot.svelte');

const u = (n: number): Uuid => {
	const v = lireUuid(`00000000-0000-4000-8000-${String(n).padStart(12, '0')}`);
	if (v === null) throw new Error('uuid');
	return v;
};
const [CAB, DOS, PIECE, AUTRE, BROUILLON] = [u(1), u(2), u(3), u(4), u(5)];

const regional = { langue: 'fr', devise: 'XOF', decimales: 0, fuseau: 'UTC', pays: 'ZZ' } as never;

/** Texte tel que Svelte l'écrit dans un contenu d'élément : `&` et `<` échappés. */
const echappe = (texte: string): string => texte.replaceAll('&', '&amp;').replaceAll('<', '&lt;');

/** Gestionnaires d'événements portés par les balises du HTML rendu : (attribut, valeur). */
function gestionnaires(html: string): [string, string][] {
	const trouves: [string, string][] = [];
	for (const balise of html.matchAll(/<[a-z][^>]*>/g)) {
		for (const a of balise[0].matchAll(/\s(on[a-z]+)="([^"]*)"/g)) trouves.push([a[1], a[2]]);
	}
	return trouves;
}

const HOSTILES = [
	'<script>alert(1)</script>',
	'<img src=x onerror=alert(1)>',
	'\u202Eevitcejni <b>gras',
	'A'.repeat(20_000),
	'😀👩‍👩‍👧‍👦🏴‍☠️ <svg onload=alert(1)>'
];

const proposition = (libelle: string): Proposition => ({
	brouillon: BROUILLON,
	version: 1,
	journal: 'AC',
	date: '2026-03-15',
	libelle,
	total_debit: '1000',
	a_revoir: false,
	niveau: 'eleve',
	raisons: ['regle_validee', 'code_inconnu_x'],
	alertes: ['tiers_nouveau'],
	origine_imputation: 'regle',
	piece: PIECE,
	etat_piece: 'proposee',
	tiers: null,
	doublons_en_attente: 1,
	eligible_lot: false,
	motifs_ineligibilite: ['doublon_en_attente']
});

const brouillon = (libelle: string): Brouillon => ({
	id: BROUILLON,
	journal: 'AC',
	date: '2026-03-15',
	libelle,
	a_revoir: false,
	version: 1,
	cree_par: u(9),
	cree_le: '2026-03-15T10:00:00Z',
	modifie_par: u(9),
	modifie_le: '2026-03-15T10:00:00Z',
	contributeurs: [],
	lignes: [{ position: 1, compte: '6011', sens: 'debit', montant: '1000' }],
	pieces: []
});

const doublon: Doublon = {
	autre: AUTRE,
	couche: 2,
	motif: 'motif_futur_inconnu',
	proposition: 'fusion',
	cree_le: '2026-03-15T10:00:00Z',
	decision: null
};

function rendreDetail(
	libelle: string,
	role: { agir: boolean; valider: boolean },
	rejetOuvert = false
): string {
	return render(Detail, {
		props: {
			cabinet: CAB,
			dossier: DOS,
			regional,
			courante: proposition(libelle),
			brouillon: brouillon(libelle),
			erreurBrouillon: null,
			pages: [{ page: 1, largeur: 100, hauteur: 200, taille: 3 }],
			erreurPages: null,
			doublons: [doublon],
			erreurDoublons: null,
			numeroPage: 1,
			peutAgir: role.agir,
			peutValider: role.valider,
			enCours: false,
			motif: '',
			surPage: () => {},
			surValider: () => {},
			surDecision: () => {},
			surMotif: () => {},
			rejetOuvert,
			surRejetOuvert: () => {},
			surRejeter: () => {}
		}
	}).body;
}

for (const texte of HOSTILES) {
	test(`détail : « ${texte.slice(0, 20)} » est rendu comme du texte, isolé`, () => {
		const html = rendreDetail(texte, { agir: true, valider: true });
		// Aucun élément injecté : le balisage du texte est échappé.
		// Le texte hostile est présent, échappé : `<` devient `&lt;`.
		assert.equal(html.includes(echappe(texte)), true);
		// Aucun élément injecté (comparaison à des sous-chaînes littérales, sans rien « nettoyer »).
		for (const balise of ['<script', '<SCRIPT', '<svg', '<b>']) {
			assert.equal(html.includes(balise), false, balise);
		}
		// Seul l'attribut de relecture d'événement de Svelte (`this.__e=event`, rendu côté serveur
		// seulement : l'application est en `ssr = false`) est admis ; aucun autre gestionnaire.
		for (const [, valeur] of gestionnaires(html)) assert.equal(valeur, 'this.__e=event');
		// La seule image est celle de la route de l'API (même origine).
		const images = [...html.matchAll(/<img[^>]*>/g)].map((m) => m[0]);
		assert.equal(images.length, 1);
		assert.match(images[0], /src="\/api\/cabinets\/[^"]+\/pieces\/[^"]+\/image\?page=1"/);
		// Le texte hostile est dans un champ isolé (`dir="auto"`).
		assert.match(html, /<strong class="[^"]*texte-externe[^"]*" dir="auto">/);
		// Un code inconnu est cité comme texte.
		assert.match(html, /motif_futur_inconnu/);
	});
}

test('détail : l’image n’a ni adresse de stockage ni texte du modèle dans son alternative', () => {
	const html = rendreDetail(HOSTILES[1], { agir: true, valider: true });
	const alt = /<img[^>]*alt="([^"]*)"/.exec(html)?.[1] ?? '';
	assert.equal(alt.includes('onerror'), false);
	assert.equal(/https?:|blob:|data:/.test(html), false);
});

test('détail : le collaborateur ne voit pas « Valider » mais la mention d’un valideur', () => {
	const collaborateur = rendreDetail('Facture', { agir: true, valider: false });
	assert.equal(collaborateur.includes('Valider l’écriture'), false);
	assert.match(collaborateur, /La validation est faite par un valideur/);
	assert.match(collaborateur, /Corriger/);
	const valideur = rendreDetail('Facture', { agir: true, valider: true });
	assert.match(valideur, /Valider l’écriture/);
	const auditeur = rendreDetail('Facture', { agir: false, valider: false });
	assert.equal(auditeur.includes('Valider l’écriture'), false);
	assert.equal(auditeur.includes('valideur'), false);
	assert.equal(auditeur.includes('Corriger'), false);
});

test('détail : « Rejeter » n’est offert qu’aux rôles qui agissent, fermé tant qu’on ne l’ouvre pas', () => {
	const html = rendreDetail('Facture', { agir: true, valider: true });
	assert.match(html, /<button[^>]*id="bouton-rejeter"[^>]*aria-expanded="false"[^>]*>\s*Rejeter…/);
	// La confirmation (motif obligatoire) n'existe pas avant l'ouverture, et rien n'est « Retraiter » ici :
	// une proposition n'est pas retraitable avant son rejet (409 `piece_non_retraitable`).
	assert.equal(html.includes('id="confirmation-rejet"'), false);
	assert.equal(html.includes('Confirmer le rejet'), false);
	assert.equal(html.includes('>Retraiter<'), false);
	assert.match(html, /rejetez d’abord la proposition/);
	const auditeur = rendreDetail('Facture', { agir: false, valider: false });
	assert.equal(auditeur.includes('Rejeter'), false);
	assert.equal(auditeur.includes('rejetez'), false);
});

test('détail : la confirmation ouverte est une boîte avec motif obligatoire, sans envoi tant que vide', () => {
	const html = rendreDetail('Facture', { agir: true, valider: true }, true);
	assert.match(html, /role="alertdialog"/);
	assert.match(html, /id="confirmation-rejet"/);
	assert.match(html, /<button[^>]*id="bouton-rejeter"[^>]*aria-expanded="true"/);
	assert.match(html, /<input[^>]*id="motif-rejet"[^>]*maxlength="1000"/);
	// Motif vide : « Confirmer le rejet » est désactivé.
	assert.match(html, /<button[^>]*disabled[^>]*>\s*Confirmer le rejet/);
	assert.match(html, /Annuler/);
	// Un rôle sans droit d'agir ne voit jamais la confirmation, même si l'état la dit ouverte.
	const auditeur = rendreDetail('Facture', { agir: false, valider: false }, true);
	assert.equal(auditeur.includes('confirmation-rejet'), false);
});

function rendrePieceRejetee(motif: string, agir: boolean, rejeu = false): string {
	return render(PieceRejetee, {
		props: {
			rejeu,
			peutRetraiter: agir,
			enCours: false,
			motif,
			surMotif: () => {},
			surRetraiter: () => {},
			surFermer: () => {}
		}
	}).body;
}

test('pièce rejetée : « Retraiter la pièce » exige un motif admis', () => {
	const vide = rendrePieceRejetee('', true);
	assert.match(vide, /<button[^>]*id="bouton-retraiter"[^>]*disabled[^>]*>/);
	const rempli = rendrePieceRejetee('Pièce mal cadrée', true);
	assert.equal(/<button[^>]*id="bouton-retraiter"[^>]*disabled/.test(rempli), false);
	assert.match(rempli, /id="bouton-retraiter"/);
	assert.match(rempli, /maxlength="1000"/);
	assert.match(rendrePieceRejetee('x', true, true), /déjà rejetée/);
});

test('pièce rejetée : le motif saisi reste du texte, et un rôle sans droit n’a pas de bouton', () => {
	for (const texte of HOSTILES) {
		const html = rendrePieceRejetee(texte, true);
		for (const balise of ['<script', '<SCRIPT', '<svg', '<img', '<b>']) {
			assert.equal(html.includes(balise), false, balise);
		}
		for (const [, valeur] of gestionnaires(html)) assert.equal(valeur, 'this.__e=event');
	}
	const sansDroit = rendrePieceRejetee('', false);
	assert.equal(sansDroit.includes('bouton-retraiter'), false);
	assert.equal(sansDroit.includes('motif-retraitement'), false);
});

test('liste : le libellé hostile est du texte isolé, sans balisage injecté', () => {
	for (const texte of HOSTILES) {
		const html = render(File, {
			props: {
				cabinet: CAB,
				dossier: DOS,
				regional,
				role: 'valideur',
				initiale: {
					propositions: [proposition(texte)],
					suivant: null,
					limites: { lot_eleves_max: 50 }
				}
			}
		}).body;
		assert.equal(html.includes(echappe(texte)), true);
		for (const balise of ['<script', '<img', '<svg', '<b>']) {
			assert.equal(html.includes(balise), false, balise);
		}
		assert.match(html, /<span class="[^"]*ligne-titre[^"]*texte-externe[^"]*"[^>]*dir="auto">/);
	}
});

test('liste vide : message, aucune action', () => {
	const html = render(File, {
		props: {
			cabinet: CAB,
			dossier: DOS,
			regional,
			role: 'valideur',
			initiale: { propositions: [], suivant: null, limites: { lot_eleves_max: 50 } }
		}
	}).body;
	assert.match(html, /Aucune proposition/);
});

// --- Lot des « élevés » (PR 16c) ----------------------------------------------------------------

function rendreBarre(plus: Record<string, unknown> = {}): string {
	return render(BarreLot, {
		props: {
			regional,
			nombre: 3,
			plafond: 50,
			laissees: 0,
			eligibles: 3,
			enCours: false,
			fige: null,
			message: null,
			surToutSelectionner: () => {},
			surToutDeselectionner: () => {},
			surDemander: () => {},
			surConfirmer: () => {},
			surAnnuler: () => {},
			...plus
		}
	}).body;
}

test('lot : la barre affiche la sélection et le plafond de l’instance, sans confirmation tant qu’on ne demande pas', () => {
	const html = rendreBarre({ plafond: 20 });
	assert.match(html, /3 propositions sélectionnées \(20 au plus par lot/);
	assert.equal(html.includes('id="confirmation-lot"'), false);
	assert.equal(html.includes('Oui, valider'), false);
	assert.match(html, /<button[^>]*id="bouton-lot"[^>]*aria-expanded="false"/);
	// Sans sélection : « Valider le lot » désactivé.
	assert.match(rendreBarre({ nombre: 0 }), /<button[^>]*id="bouton-lot"[^>]*disabled/);
	// Au-delà du plafond : désactivé et message.
	const trop = rendreBarre({ nombre: 4, plafond: 3 });
	assert.match(trop, /<button[^>]*id="bouton-lot"[^>]*disabled/);
	assert.match(trop, /Un lot compte 3 propositions au plus/);
	// Éligibles laissés de côté : dit.
	assert.match(
		rendreBarre({ laissees: 2, plafond: 5 }),
		/2 éligibles de plus n’ont pas pu être sélectionnées/
	);
});

const U1 = u(31);
const U2 = u(32);
const U3 = u(33);
const figeDe = (nombre: number, montants: { devise: string; total: string }[]) => ({
	elements: [U1, U2, U3].slice(0, Math.max(nombre, 0)).map((b) => ({ brouillon: b, version: 1 })),
	nombre,
	total: { nombre, montants }
});

test('lot : la confirmation rappelle « définitive » et « tout ou rien », avec nombre et montant du lot figé', () => {
	const html = rendreBarre({ fige: figeDe(3, [{ devise: 'ZZD', total: '1500.5' }]) });
	assert.match(html, /role="alertdialog"/);
	assert.match(html, /aria-modal="true"/);
	assert.match(html, /Valider définitivement 3 écritures/);
	assert.match(html, /pour un total de/);
	assert.match(html, /1\u202f500,5\u00a0ZZD/);
	assert.match(html, /<strong>définitive<\/strong>/);
	assert.match(html, /<strong>tout ou rien<\/strong>/);
	assert.match(html, /Oui, valider définitivement le lot/);
	assert.match(html, /Échap ferme cette confirmation\s+sans rien valider/);
	// Le reste de la barre est inerte pendant la confirmation (boîte modale), sans autofocus.
	assert.match(html, /<div class="barre-lot[^"]*" inert/);
	assert.equal(html.includes('autofocus'), false);
	// Le nombre affiché est celui du lot figé, pas celui de la sélection courante (ici 7).
	const decale = rendreBarre({ nombre: 7, fige: figeDe(2, [{ devise: 'ZZD', total: '10' }]) });
	assert.match(decale, /Valider définitivement 2 écritures/);
	assert.equal(decale.includes('Valider définitivement 7'), false);
	// Envoi en cours : confirmation désactivée (double envoi).
	assert.match(
		rendreBarre({ enCours: true, fige: figeDe(3, [{ devise: 'ZZD', total: '1' }]) }),
		/<button[^>]*id="bouton-confirmer-lot"[^>]*disabled/
	);
	// Lot vide ou au-delà du plafond : le bouton de confirmation est refusé.
	for (const fige of [figeDe(0, []), figeDe(3, [{ devise: 'ZZD', total: '1' }])]) {
		const h = rendreBarre({ plafond: fige.nombre === 0 ? 50 : 2, fige });
		assert.match(h, /<button[^>]*id="bouton-confirmer-lot"[^>]*disabled/);
	}
	// Sans confirmation : la barre n'est pas inerte.
	assert.equal(/<div class="barre-lot[^"]*" inert/.test(rendreBarre()), false);
	// Plusieurs devises : un total chacune, jamais additionnées.
	const deux = rendreBarre({
		fige: figeDe(3, [
			{ devise: 'ZZD', total: '10' },
			{ devise: 'ZZE', total: '20' }
		])
	});
	assert.match(deux, /10\u00a0ZZD/);
	assert.match(deux, /20\u00a0ZZE/);
	assert.equal(deux.includes('30'), false);
});

test('lot : un message visible dit pourquoi le lot n’est pas proposé ou pourquoi la confirmation est fermée', () => {
	const html = rendreBarre({ message: 'La file a changé & <b>x</b>' });
	assert.match(html, /role="alert">La file a changé &amp; &lt;b>x&lt;\/b>/);
	assert.equal(html.includes('<b>'), false);
});

test('lot : un libellé hostile dans les refus est du texte isolé, les codes sont libellés par l’interface', () => {
	for (const texte of HOSTILES) {
		const html = render(ResultatLot, {
			props: {
				succes: null,
				refus: [
					{ libelle: texte, motifs: ['Le niveau n’est pas « élevé ».'] },
					{ libelle: null, motifs: ['x'] }
				],
				cabinet: CAB,
				dossier: DOS,
				surFermer: () => {}
			}
		}).body;
		assert.equal(html.includes(echappe(texte)), true);
		for (const balise of ['<script', '<SCRIPT', '<svg', '<img', '<b>']) {
			assert.equal(html.includes(balise), false, balise);
		}
		for (const [, valeur] of gestionnaires(html)) assert.equal(valeur, 'this.__e=event');
		assert.match(html, /<strong class="texte-externe[^"]*" dir="auto">/);
		assert.match(html, /aucune écriture n’a été validée/);
		assert.match(html, /Recharger la file/);
		assert.match(html, /absente de la file affichée/);
	}
});

test('lot : le succès dit le nombre validé et les déjà validés', () => {
	const rendre = (valides: number, deja: number) =>
		render(ResultatLot, {
			props: {
				succes: { valides, deja_valides: deja },
				refus: null,
				cabinet: CAB,
				dossier: DOS,
				surFermer: () => {}
			}
		}).body;
	assert.match(rendre(3, 0), /3 écritures validées/);
	assert.match(rendre(1, 2), /1 écriture validée/);
	assert.match(rendre(1, 2), /2 propositions déjà validées/);
	assert.match(rendre(0, 2), /Aucune écriture nouvelle/);
});

function rendreFile(role: string, propositions: Proposition[]): string {
	return render(File, {
		props: {
			cabinet: CAB,
			dossier: DOS,
			regional,
			role,
			initiale: { propositions, suivant: null, limites: { lot_eleves_max: 2 } }
		}
	}).body;
}

test('lot : cases et barre seulement pour administrateur et valideur, seulement pour les élevés éligibles', () => {
	const eleve = {
		...proposition('Facture'),
		eligible_lot: true,
		brouillon: u(10),
		doublons_en_attente: 0
	};
	const moyen = { ...eleve, brouillon: u(11), niveau: 'moyen' };
	const ineligible = { ...eleve, brouillon: u(12), eligible_lot: false };
	for (const role of ['administrateur', 'valideur']) {
		const html = rendreFile(role, [eleve, moyen, ineligible]);
		assert.equal([...html.matchAll(/class="case-lot[^"]*"/g)].length, 1, role);
		assert.match(html, /id="bouton-lot"/);
		// Le plafond affiché vient de l'API (2), pas d'une valeur du code.
		assert.match(html, /\(2 au plus par lot/);
		// Rien n'est coché au chargement : aucune sélection implicite.
		assert.equal(/<input[^>]*checked/.test(html), false);
		assert.equal(html.includes('id="confirmation-lot"'), false);
	}
	for (const role of ['collaborateur', 'auditeur']) {
		const html = rendreFile(role, [eleve]);
		assert.equal(html.includes('case-lot'), false, role);
		assert.equal(html.includes('bouton-lot'), false, role);
	}
});
