<!--
	Échéances des lignes d'un tiers. L'API ne liste pas les échéances par tiers : l'écran lit les
	lignes ouvertes du tiers (lettrage), puis demande au serveur les échéances de leurs écritures,
	par lots. Le serveur calcule échéance effective, statut, situation et retard.
-->
<script lang="ts">
	import { ErreurApi } from '#lib/api/erreurs.ts';
	import { lireEcheances, type EcheancesEcriture } from '#lib/api/echeancier.ts';
	import { lireLettrageTiers, type LectureLettrage } from '#lib/api/lettrage.ts';
	import type { Uuid } from '#lib/api/types.ts';
	import { api } from '#lib/application.ts';
	import TableEcheances from '#lib/composants/echeancier/TableEcheances.svelte';
	import MessageErreur from '#lib/composants/MessageErreur.svelte';
	import { LIGNES_PAR_PAGE, ecrituresOuvertes } from '#lib/lettrage.ts';
	import type { Regional } from '#lib/regional.ts';

	interface Props {
		cabinet: Uuid;
		dossier: Uuid;
		regional: Regional;
		tiers: Uuid;
		/** Première page des lignes du tiers, déjà lue. */
		lecture: LectureLettrage;
		peutReviser: boolean;
	}

	let { cabinet, dossier, regional, tiers, lecture, peutReviser }: Props = $props();

	/** Écritures lues par clic : bornent le nombre de lectures lancées d'un coup. */
	const LOT = 10;

	// svelte-ignore state_referenced_locally
	const initiales = ecrituresOuvertes(lecture.comptes.flatMap((c) => c.lignes));
	let numeros = $state(new Map<string, string>(initiales.numeros));
	let attente = $state<string[]>(initiales.ids);
	// svelte-ignore state_referenced_locally
	let suivant = $state<string | null>(lecture.suivant);
	let echeances = $state<EcheancesEcriture[]>([]);
	let enCours = $state(false);
	let erreur = $state<ErreurApi | null>(null);
	let demarre = $state(false);

	async function chargerLot(): Promise<void> {
		enCours = true;
		erreur = null;
		demarre = true;
		try {
			if (attente.length === 0 && suivant !== null) {
				const page = await lireLettrageTiers(api, cabinet, dossier, tiers, {
					limite: LIGNES_PAR_PAGE,
					apres: suivant
				});
				const lues = ecrituresOuvertes(page.comptes.flatMap((c) => c.lignes));
				attente = lues.ids;
				numeros = new Map([...numeros, ...lues.numeros]);
				suivant = page.suivant;
			}
			const lot = attente.slice(0, LOT);
			const lues: EcheancesEcriture[] = [];
			for (const id of lot) lues.push(await lireEcheances(api, cabinet, dossier, id));
			echeances = [...echeances, ...lues];
			attente = attente.slice(lot.length);
		} catch (e) {
			if (!(e instanceof ErreurApi)) throw e;
			erreur = e;
		} finally {
			enCours = false;
		}
	}

	const resteAFaire = $derived(attente.length > 0 || suivant !== null);
</script>

{#if erreur}
	<MessageErreur {erreur} contexte="Les échéances n’ont pas pu être lues." />
{/if}

{#if !demarre && attente.length === 0 && suivant === null}
	<p>Aucune ligne ouverte pour ce tiers : aucune échéance à suivre.</p>
{:else}
	{#if !demarre}
		<p>
			{attente.length}{suivant === null ? '' : ' écritures ou plus'}
			{attente.length > 1 ? 'écritures ont' : 'écriture a'} des lignes ouvertes pour ce tiers.
		</p>
	{/if}
	{#if echeances.length > 0}
		<TableEcheances
			{cabinet}
			{dossier}
			{regional}
			bind:ecritures={echeances}
			{numeros}
			filtreTiers={tiers}
			noms={new Map()}
			{peutReviser}
		/>
	{/if}
	{#if resteAFaire}
		<p>
			<button
				type="button"
				class="bouton bouton-secondaire"
				disabled={enCours}
				onclick={chargerLot}
			>
				{demarre ? 'Charger les échéances suivantes' : 'Afficher les échéances'}
			</button>
		</p>
		<p class="aide">
			L’API ne liste pas les échéances par tiers : elles sont lues écriture par écriture, par lots
			de {LOT}.
		</p>
	{/if}
{/if}
