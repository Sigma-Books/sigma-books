<!--
	Échéances des lignes d'un tiers (et des sources de ses fusions non rompues), lues par le serveur
	en une route (`GET …/echeances/tiers/{tiers}`), page par page, dans l'ordre de la chaîne. Le
	serveur calcule échéance effective, statut, situation et retard, et filtre les lignes ouvertes
	(`ouvertes=true`, résiduel non nul). Odoo `account_move_views.xml:258-266` : lignes par
	partenaire avec `date_maturity` ; l'ordre de la chaîne plutôt que par échéance est celui du
	serveur (l'échéance effective est calculée, elle ne sert pas de curseur). Choix Sigma : les
	échéances soldées ne s'affichent que sur demande.
-->
<script lang="ts">
	import { ErreurApi } from '#lib/api/erreurs.ts';
	import {
		ECHEANCES_PAR_PAGE,
		lireEcheancesTiers,
		type EcheancesTiers
	} from '#lib/api/echeancier.ts';
	import type { Uuid } from '#lib/api/types.ts';
	import { api } from '#lib/application.ts';
	import TableEcheances from '#lib/composants/echeancier/TableEcheances.svelte';
	import MessageErreur from '#lib/composants/MessageErreur.svelte';
	import { ajouterPageEcheances, echeancesVides } from '#lib/echeancier.ts';
	import type { Regional } from '#lib/regional.ts';

	interface Props {
		cabinet: Uuid;
		dossier: Uuid;
		regional: Regional;
		tiers: Uuid;
		/** Noms des tiers du dossier, par identifiant (les lignes des sources d'une fusion portent leur tiers d'origine). */
		noms: ReadonlyMap<string, string>;
		/** Première page des échéances ouvertes du tiers, déjà lue. */
		lecture: EcheancesTiers;
		peutReviser: boolean;
	}

	let { cabinet, dossier, regional, tiers, noms, lecture, peutReviser }: Props = $props();

	// Ce composant est recréé pour chaque tiers (`{#key}` de la page) : l'état initial est celui de
	// la première page, relue par `changerFiltre`.
	// svelte-ignore state_referenced_locally
	const depart = ajouterPageEcheances(echeancesVides(), lecture);
	let ecritures = $state(depart.ecritures);
	let numeros = $state(depart.numeros);
	let libelles = $state(depart.libelles);
	// svelte-ignore state_referenced_locally
	let suivant = $state<string | null>(lecture.suivant);
	let avecSoldees = $state(false);
	let enCours = $state(false);
	let erreur = $state<ErreurApi | null>(null);

	/** Lit une page (la première si `apres` est absent) avec le filtre courant. */
	function lire(apres?: string): Promise<EcheancesTiers> {
		return lireEcheancesTiers(api, cabinet, dossier, tiers, {
			limite: ECHEANCES_PAR_PAGE,
			ouvertes: !avecSoldees,
			...(apres === undefined ? {} : { apres })
		});
	}

	async function chargerSuite(): Promise<void> {
		if (suivant === null || enCours) return;
		enCours = true;
		erreur = null;
		try {
			const page = await lire(suivant);
			const fusion = ajouterPageEcheances({ ecritures, numeros, libelles }, page);
			({ ecritures, numeros, libelles } = fusion);
			suivant = page.suivant;
		} catch (e) {
			if (!(e instanceof ErreurApi)) throw e;
			erreur = e;
		} finally {
			enCours = false;
		}
	}

	/** Le filtre change : la lecture repart de la première page. */
	async function changerFiltre(soldees: boolean): Promise<void> {
		if (enCours) return;
		avecSoldees = soldees;
		enCours = true;
		erreur = null;
		try {
			const page = await lire();
			({ ecritures, numeros, libelles } = ajouterPageEcheances(echeancesVides(), page));
			suivant = page.suivant;
		} catch (e) {
			if (!(e instanceof ErreurApi)) throw e;
			erreur = e;
		} finally {
			enCours = false;
		}
	}
</script>

{#if erreur}
	<MessageErreur {erreur} contexte="Les échéances n’ont pas pu être lues." />
{/if}

<div class="barre-actions">
	<label class="choix-bom">
		<input
			type="checkbox"
			checked={avecSoldees}
			disabled={enCours}
			onchange={(e) => changerFiltre(e.currentTarget.checked)}
		/>
		Afficher aussi les échéances soldées
	</label>
</div>

{#if ecritures.length === 0}
	<p>
		{avecSoldees
			? 'Aucune échéance pour ce tiers.'
			: 'Aucune ligne ouverte pour ce tiers : aucune échéance à suivre.'}
	</p>
{:else}
	<TableEcheances
		{cabinet}
		{dossier}
		{regional}
		bind:ecritures
		{numeros}
		{libelles}
		filtreTiers={null}
		{noms}
		{peutReviser}
	/>
{/if}

{#if suivant !== null}
	<p>
		<button
			type="button"
			class="bouton bouton-secondaire"
			disabled={enCours}
			onclick={chargerSuite}
		>
			{enCours ? 'Chargement…' : 'Charger les échéances suivantes'}
		</button>
	</p>
	<p class="aide">Les échéances sont lues par pages de {ECHEANCES_PAR_PAGE} lignes au plus.</p>
{/if}
